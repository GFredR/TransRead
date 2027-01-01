// 阶段 3B/3C 最小 IPC 验证前端：只调用 tr-desktop 暴露的命令并展示返回。
// 阅读器分页 / 主题 / 正式翻译面板属于阶段 4，这里刻意不做。

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const shelfEl = document.getElementById("shelf");
const countEl = document.getElementById("book-count");
const emptyHintEl = document.getElementById("empty-hint");
const detailEl = document.getElementById("detail");
const placeholderEl = document.getElementById("detail-placeholder");
const toastEl = document.getElementById("toast");
const refreshBtn = document.getElementById("refresh");

// 阶段 3C：翻译面板元素
const translatePanelEl = document.getElementById("translate-panel");
const cfgEndpointEl = document.getElementById("cfg-endpoint");
const cfgModelEl = document.getElementById("cfg-model");
const cfgSourceEl = document.getElementById("cfg-source");
const cfgTargetEl = document.getElementById("cfg-target");
const cfgKeyEl = document.getElementById("cfg-key");
const cfgSaveBtn = document.getElementById("cfg-save");
const cfgTestBtn = document.getElementById("cfg-test");
const translateChapterBtn = document.getElementById("translate-chapter");
const translateBookBtn = document.getElementById("translate-book");
const translateCancelBtn = document.getElementById("translate-cancel");
const progressBarEl = document.getElementById("progress-bar");
const translateStatusEl = document.getElementById("translate-status");
const testResultEl = document.getElementById("test-result");

let toastTimer = null;
let currentBook = null;
let translating = false;

function showToast(message) {
  toastEl.textContent = message;
  toastEl.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { toastEl.hidden = true; }, 4000);
}

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function resultCard(command, payload) {
  const card = el("div", "result-card");
  card.appendChild(el("h4", "", command));
  card.appendChild(el("pre", "", JSON.stringify(payload, null, 2)));
  return card;
}

function errorCard(command, message) {
  const card = el("div", "result-card");
  card.appendChild(el("h4", "", command));
  card.appendChild(el("pre", "result-error", `ERROR: ${message}`));
  return card;
}

// ---------------------------------------------------------------------------
// 阶段 3B：书架与只读命令
// ---------------------------------------------------------------------------

async function loadShelf() {
  shelfEl.innerHTML = "";
  let books;
  try {
    books = await invoke("list_books");
  } catch (err) {
    showToast(`list_books 失败：${err}`);
    emptyHintEl.hidden = false;
    return;
  }
  countEl.textContent = `${books.length} 本`;
  emptyHintEl.hidden = books.length !== 0;

  for (const book of books) {
    const card = el("button", "book-card");
    card.type = "button";
    card.appendChild(el("div", "book-title", book.title || "(无标题)"));
    card.appendChild(
      el(
        "div",
        "book-meta",
        `${book.author || "未知作者"} · ${book.chapters.length} 章 · 已译 ${book.translatedCount} 段`
      )
    );
    card.addEventListener("click", () => inspectBook(book));
    shelfEl.appendChild(card);
  }
}

async function inspectBook(book) {
  currentBook = book;
  placeholderEl.hidden = true;
  detailEl.hidden = false;
  detailEl.innerHTML = "";
  translatePanelEl.hidden = false;
  if (!translating) {
    translateStatusEl.textContent = "尚未开始翻译";
    progressBarEl.style.width = "0%";
    testResultEl.textContent = "";
  }

  const header = el("div", "detail-header");
  header.appendChild(el("h3", "", book.title || "(无标题)"));
  header.appendChild(el("div", "book-meta", `id: ${book.id} · 指纹: ${book.contentHash}`));
  detailEl.appendChild(header);

  const jobs = [
    ["open_book", { bookId: book.id }],
    [
      "get_book_pages",
      {
        bookId: book.id,
        fontScale: 1.6,
        dualPage: false,
        mode: "translated",
        currentHref: "",
        currentPages: 0,
      },
    ],
    ["get_translations", { bookId: book.id }],
    ["get_chapter_html", { bookId: book.id, chapterIndex: 0 }],
  ];

  for (const [command, args] of jobs) {
    try {
      const data = await invoke(command, args);
      if (command === "get_chapter_html") {
        detailEl.appendChild(
          resultCard(command, { length: data.length, preview: data.slice(0, 180) })
        );
      } else if (command === "get_translations") {
        detailEl.appendChild(
          resultCard(command, {
            bookId: data.bookId,
            count: data.count,
            chapters: Object.keys(data.chapters).length,
          })
        );
      } else {
        detailEl.appendChild(resultCard(command, data));
      }
    } catch (err) {
      detailEl.appendChild(errorCard(command, String(err)));
    }
  }
}

// ---------------------------------------------------------------------------
// 阶段 3C：翻译设置 / 连通性 / 后台翻译与进度事件
// ---------------------------------------------------------------------------

function setTranslating(on) {
  translating = on;
  translateChapterBtn.disabled = on;
  translateBookBtn.disabled = on;
  cfgSaveBtn.disabled = on;
  translateCancelBtn.disabled = !on;
}

async function loadConfig() {
  try {
    const cfg = await invoke("get_translation_config");
    cfgEndpointEl.value = cfg.endpoint || "";
    cfgModelEl.value = cfg.model || "";
    cfgSourceEl.value = cfg.sourceLanguage || "auto";
    cfgTargetEl.value = cfg.targetLanguage || "zh-CN";
    cfgKeyEl.value = "";
    cfgKeyEl.placeholder = cfg.hasKey ? "已保存（留空保持不变）" : "请输入 API Key";
  } catch (err) {
    showToast(`读取翻译配置失败：${err}`);
  }
}

async function saveConfig() {
  cfgSaveBtn.disabled = true;
  try {
    const saved = await invoke("save_translation_config", {
      input: {
        endpoint: cfgEndpointEl.value.trim(),
        model: cfgModelEl.value.trim(),
        glossary: "",
        sourceLanguage: cfgSourceEl.value.trim() || "auto",
        targetLanguage: cfgTargetEl.value.trim() || "zh-CN",
        apiKey: cfgKeyEl.value.trim(),
      },
    });
    cfgKeyEl.value = "";
    cfgKeyEl.placeholder = saved.hasKey ? "已保存（留空保持不变）" : "请输入 API Key";
    showToast("翻译配置已保存");
  } catch (err) {
    showToast(`保存配置失败：${err}`);
  } finally {
    cfgSaveBtn.disabled = translating;
  }
}

async function testConnection() {
  testResultEl.textContent = "正在测试连通性…";
  cfgTestBtn.disabled = true;
  try {
    const reply = await invoke("test_connection");
    testResultEl.textContent = `连通性测试通过：${reply}`;
  } catch (err) {
    testResultEl.textContent = `连通性测试失败：${err}`;
  } finally {
    cfgTestBtn.disabled = false;
  }
}

async function startTranslate(wholeBook) {
  if (!currentBook) {
    showToast("请先在左侧选择一本书");
    return;
  }
  setTranslating(true);
  progressBarEl.style.width = "0%";
  translateStatusEl.textContent = wholeBook ? "准备翻译全书…" : "准备翻译当前章…";
  try {
    await invoke("translate_book", {
      request: {
        bookId: currentBook.id,
        chapterIndex: 0,
        wholeBook,
      },
    });
  } catch (err) {
    setTranslating(false);
    translateStatusEl.textContent = `无法开始翻译：${err}`;
    showToast(`无法开始翻译：${err}`);
  }
}

async function cancelTranslate() {
  try {
    const cancelled = await invoke("cancel_translation");
    showToast(cancelled ? "已请求取消翻译" : "当前没有进行中的翻译");
  } catch (err) {
    showToast(`取消失败：${err}`);
  }
}

function handleProgress(payload) {
  if (!currentBook || payload.bookId !== currentBook.id) return;
  if (payload.statusText) {
    translateStatusEl.textContent = payload.statusText;
  }
  if (typeof payload.progress === "number") {
    const pct = Math.max(0, Math.min(100, payload.progress * 100));
    progressBarEl.style.width = `${pct}%`;
  }
  if (payload.kind === "done") {
    setTranslating(false);
    progressBarEl.style.width = "100%";
    showToast(payload.statusText || "翻译完成");
    loadShelf();
  } else if (payload.kind === "cancelled") {
    setTranslating(false);
    showToast(payload.statusText || "已取消");
  } else if (payload.kind === "failed") {
    setTranslating(false);
    const detail = payload.detail ? `（${payload.detail}）` : "";
    translateStatusEl.textContent = `${payload.statusText || "翻译失败"}${detail}`;
    showToast(payload.statusText || "翻译失败");
  }
}

refreshBtn.addEventListener("click", loadShelf);
cfgSaveBtn.addEventListener("click", saveConfig);
cfgTestBtn.addEventListener("click", testConnection);
translateChapterBtn.addEventListener("click", () => startTranslate(false));
translateBookBtn.addEventListener("click", () => startTranslate(true));
translateCancelBtn.addEventListener("click", cancelTranslate);

setTranslating(false);
listen("translate://progress", (event) => handleProgress(event.payload));
loadConfig();
loadShelf();
