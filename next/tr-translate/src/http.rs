//! 真实 HTTP 传输：`reqwest::blocking` 实现 `Transport`。
//!
//! 协议构造（请求体 / system prompt）与响应解析（401/403/429 判定）都在 `client.rs`，
//! 本模块只负责把 `ChatRequest` 发到 `endpoint` 并原样带回 `(status, body)`。
//!
//! 设计取舍：
//! - 用 blocking 客户端：引擎执行体是同步的，Tauri 侧放到后台线程跑即可，不引入 async 传染；
//! - 每次新建 `reqwest::blocking::Client` 代价较高，所以 `ReqwestTransport` 持有复用实例；
//! - 网络错误映射为 `TranslateError::Network`，引擎会按「可重试」处理（与超时/抖动一致）。

use std::time::Duration;

use reqwest::blocking::Client;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};

use crate::client::{ChatRequest, HttpOutcome, Transport};
use crate::error::{Result, TranslateError};

/// 默认连接超时（秒）：够国内网络抖动，又不至于让任务卡死
const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 15;
/// 默认整请求超时（秒）：一批 8 段译文在免费模型上可能较慢
const DEFAULT_TIMEOUT_SECS: u64 = 120;

/// 用 reqwest blocking 客户端发 OpenAI 兼容 chat/completions 请求。
pub struct ReqwestTransport {
    client: Client,
    endpoint: String,
    api_key: String,
}

impl ReqwestTransport {
    /// 按 endpoint + api_key 构造。api_key 为空时不带 Authorization 头（如本机 Ollama）。
    pub fn new(endpoint: &str, api_key: &str) -> Result<Self> {
        Self::with_timeout(endpoint, api_key, DEFAULT_TIMEOUT_SECS)
    }

    pub fn with_timeout(endpoint: &str, api_key: &str, timeout_secs: u64) -> Result<Self> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(timeout_secs.max(1)))
            .build()
            .map_err(|e| TranslateError::Network(format!("创建 HTTP 客户端失败: {}", e)))?;
        Ok(Self {
            client,
            endpoint: endpoint.trim().to_string(),
            api_key: api_key.trim().to_string(),
        })
    }
}

impl Transport for ReqwestTransport {
    fn send(&self, request: &ChatRequest) -> Result<HttpOutcome> {
        if self.endpoint.is_empty() {
            return Err(TranslateError::Parse("接口地址（endpoint）为空".to_string()));
        }
        let body = serde_json::to_string(request)
            .map_err(|e| TranslateError::Parse(format!("请求序列化失败: {}", e)))?;
        let mut builder = self
            .client
            .post(&self.endpoint)
            .header(CONTENT_TYPE, "application/json")
            .body(body);
        if !self.api_key.is_empty() {
            builder = builder.header(AUTHORIZATION, format!("Bearer {}", self.api_key));
        }
        let response = builder
            .send()
            .map_err(|e| TranslateError::Network(format!("网络请求失败: {}", e)))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .map_err(|e| TranslateError::Network(format!("读取响应失败: {}", e)))?;
        Ok(HttpOutcome { status, body: text })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    /// 起一个只应答一次的本地 HTTP 服务，返回 (endpoint, 收到的原始请求)。
    fn one_shot_server(status_line: &'static str, body: &'static str) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地端口失败");
        let addr = listener.local_addr().expect("读取地址失败");
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept 失败");
            let mut buf = [0u8; 8192];
            let mut raw = String::new();
            // 读到请求头结束 + 简单读一轮 body 即可（单测不追求完整分帧）
            loop {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        raw.push_str(&String::from_utf8_lossy(&buf[..n]));
                        if raw.contains("\r\n\r\n") && raw.len() >= 64 {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let response = format!(
                "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                status_line,
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
            raw
        });
        (format!("http://{}/v4/chat/completions", addr), handle)
    }

    fn sample_request() -> ChatRequest {
        ChatRequest {
            model: "glm-4.7-flash".into(),
            messages: vec![crate::client::ChatMessage {
                role: "user".into(),
                content: "0|Hello".into(),
            }],
            temperature: 0.15,
            max_tokens: 4095,
        }
    }

    #[test]
    fn sends_post_with_bearer_token_and_returns_body() {
        let (endpoint, handle) = one_shot_server("200 OK", r#"{"choices":[]}"#);
        let transport = ReqwestTransport::new(&endpoint, "test-key-123").unwrap();
        let outcome = transport.send(&sample_request()).unwrap();
        assert_eq!(outcome.status, 200);
        assert_eq!(outcome.body, r#"{"choices":[]}"#);

        let raw = handle.join().expect("服务线程 panic");
        assert!(raw.starts_with("POST /v4/chat/completions HTTP/1.1"), "raw={}", raw);
        assert!(raw.to_lowercase().contains("authorization: bearer test-key-123"), "raw={}", raw);
        assert!(raw.contains(r#""model":"glm-4.7-flash""#), "raw={}", raw);
        assert!(raw.contains(r#""max_tokens":4095"#), "raw={}", raw);
    }

    #[test]
    fn preserves_non_200_status_for_engine_classification() {
        let (endpoint, handle) = one_shot_server("429 Too Many Requests", r#"{"error":{"message":"overload"}}"#);
        let transport = ReqwestTransport::new(&endpoint, "k").unwrap();
        let outcome = transport.send(&sample_request()).unwrap();
        assert_eq!(outcome.status, 429);
        assert!(outcome.body.contains("overload"));
        let _ = handle.join();
    }

    #[test]
    fn empty_key_omits_authorization_header() {
        let (endpoint, handle) = one_shot_server("200 OK", "{}");
        let transport = ReqwestTransport::new(&endpoint, "").unwrap();
        let outcome = transport.send(&sample_request()).unwrap();
        assert_eq!(outcome.status, 200);
        let raw = handle.join().expect("服务线程 panic");
        assert!(!raw.to_lowercase().contains("authorization:"), "raw={}", raw);
    }

    #[test]
    fn empty_endpoint_is_rejected_before_network() {
        let transport = ReqwestTransport::new("  ", "k").unwrap();
        let err = transport.send(&sample_request()).unwrap_err();
        assert!(matches!(err, TranslateError::Parse(_)), "err={:?}", err);
    }

    #[test]
    fn connection_refused_maps_to_network_error() {
        // 取一个刚释放的本地端口，几乎必然拒绝连接
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let transport = ReqwestTransport::with_timeout(&format!("http://{}/v4", addr), "k", 2).unwrap();
        let err = transport.send(&sample_request()).unwrap_err();
        assert!(matches!(err, TranslateError::Network(_)), "err={:?}", err);
    }
}
