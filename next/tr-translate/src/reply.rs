//! 模型回复的 `编号|译文` 容错解析，逐行移植 Swift `OpenAIClient.parseNumberedReply`。
//!
//! 容错点（都是实测踩过的坑，见 docs/BUGFIX-LOG.md）：
//!   - 分隔符兼容 半/全角竖线、点号、顿号、半/全角冒号、右括号
//!   - 模型包裹的 ``` / ~~~ 代码围栏行跳过，但围栏内的编号行照常解析
//!   - 「以下是翻译：」等前后缀噪声行不并入译文
//!   - 无编号续行并入上一段（模型把长译文拆多行时不丢半段）
//!   - 严格只收 expected 内的编号，模型自造行号整行丢弃且不接收续行
//!   - 最后过滤纯空译文

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;

fn head_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(\d+)\s*[|｜.、:：)]\s*(.*)$").unwrap())
}

const NOISE_PREFIXES: &[&str] = &["以下", "翻译", "注：", "注意", "说明", "以下是", "译文如下"];

/// 解析 `编号|译文` 格式的回复。
/// `expected` 为本批请求的段落序号；返回 序号 → 译文，只含非空译文。
pub fn parse_numbered_reply(content: &str, expected: &[usize]) -> BTreeMap<usize, String> {
    let expected_set: HashSet<usize> = expected.iter().copied().collect();
    let mut result: BTreeMap<usize, String> = BTreeMap::new();
    let mut last_idx: Option<usize> = None;

    // Swift split(separator:"\n", omittingEmptySubsequences:false) 保留空行
    for raw in content.split('\n') {
        let trimmed = raw.trim();
        // 代码围栏行跳过；围栏内编号行仍会被下面的逻辑解析
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }

        if let Some(caps) = head_regex().captures(raw) {
            let idx_str = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let text = caps.get(2).map(|m| m.as_str()).unwrap_or("").trim();
            if let Ok(idx) = idx_str.parse::<usize>() {
                // 只收 expected 内编号；越界编号整行丢弃且不接收后续续行
                if !expected_set.contains(&idx) {
                    last_idx = None;
                    continue;
                }
                result.insert(idx, text.to_string());
                last_idx = Some(idx);
                continue;
            }
            // 数字溢出（超大编号）：视作越界行
            last_idx = None;
            continue;
        }

        // 无编号续行：并入上一段（说明性前缀行不并入，防止污染译文）
        if let Some(idx) = last_idx {
            if !NOISE_PREFIXES.iter().any(|p| trimmed.starts_with(p)) {
                if let Some(entry) = result.get_mut(&idx) {
                    entry.push('\n');
                    entry.push_str(trimmed);
                }
            }
        }
    }

    // 清掉纯空译文
    result.retain(|_, v| !v.trim().is_empty());
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(s: &str) -> String {
        let m = parse_numbered_reply(s, &[0, 1, 2, 5, 13]);
        m.get(&0).cloned().unwrap_or_default()
    }

    #[test]
    fn standard_numbered_lines() {
        let m = parse_numbered_reply("0|Hello\n1|World\n2|测试", &[0, 1, 2]);
        assert_eq!(m.get(&0).map(String::as_str), Some("Hello"));
        assert_eq!(m.get(&1).map(String::as_str), Some("World"));
        assert_eq!(m.get(&2).map(String::as_str), Some("测试"));
    }

    #[test]
    fn tolerant_separators_fullwidth_dot_colon_paren() {
        // 注意：Swift 正则只有「半角 )」，不含全角 ）；这里忠实对齐，不擅自增强。
        let m = parse_numbered_reply("0｜全角竖线\n1.点号\n2、顿号\n5:冒号\n13)右括号", &[0, 1, 2, 5, 13]);
        assert_eq!(m.get(&0).map(String::as_str), Some("全角竖线"));
        assert_eq!(m.get(&1).map(String::as_str), Some("点号"));
        assert_eq!(m.get(&2).map(String::as_str), Some("顿号"));
        assert_eq!(m.get(&5).map(String::as_str), Some("冒号"));
        assert_eq!(m.get(&13).map(String::as_str), Some("右括号"));
    }

    #[test]
    fn continuation_lines_join_previous_paragraph() {
        let m = parse_numbered_reply("0|这是第一行\n这是续行\n还在续\n1|第二段", &[0, 1]);
        assert_eq!(m.get(&0).map(String::as_str), Some("这是第一行\n这是续行\n还在续"));
        assert_eq!(m.get(&1).map(String::as_str), Some("第二段"));
    }

    #[test]
    fn code_fence_lines_skipped_but_inner_numbered_kept() {
        let content = "```markdown\n0|保留我\n```\n~~~text\n1|也保留\n~~~";
        let m = parse_numbered_reply(content, &[0, 1]);
        assert_eq!(m.get(&0).map(String::as_str), Some("保留我"));
        assert_eq!(m.get(&1).map(String::as_str), Some("也保留"));
        assert!(!m.values().any(|v| v.contains("```") || v.contains("~~~")));
    }

    #[test]
    fn noise_prefix_not_merged_into_translation() {
        let content = "0|正确译文\n以下是翻译说明\n注意：这段不该并入\n1|下一段";
        let m = parse_numbered_reply(content, &[0, 1]);
        assert_eq!(m.get(&0).map(String::as_str), Some("正确译文"));
        assert!(!m[&0].contains("以下是"));
        assert!(!m[&0].contains("注意"));
    }

    #[test]
    fn unexpected_index_dropped_and_stops_continuation() {
        // 99 不在 expected：整行丢弃，且其后续续行不得并入上一段
        let content = "0|正常\n99|伪造行号\n这条续行不应并入0\n1|下一段";
        let m = parse_numbered_reply(content, &[0, 1]);
        assert_eq!(m.len(), 2);
        assert_eq!(m.get(&0).map(String::as_str), Some("正常"));
        assert_eq!(m.get(&1).map(String::as_str), Some("下一段"));
    }

    #[test]
    fn empty_translations_filtered_out() {
        let m = parse_numbered_reply("0|   \n1|有内容", &[0, 1]);
        assert!(!m.contains_key(&0), "纯空译文应被过滤");
        assert_eq!(m.get(&1).map(String::as_str), Some("有内容"));
    }

    #[test]
    fn system_prompt_prefix_does_not_pollute() {
        // 「译文如下：」在噪声前缀内，且它在任何编号行之前 → 无 lastIdx，天然被跳过
        let v = one("译文如下：\n0|你好");
        assert_eq!(v, "你好");
    }

    #[test]
    fn blank_lines_preserved_as_continuation_boundary() {
        let m = parse_numbered_reply("0|第一段\n\n1|第二段", &[0, 1]);
        assert_eq!(m.get(&0).map(String::as_str), Some("第一段"));
        assert_eq!(m.get(&1).map(String::as_str), Some("第二段"));
    }
}
