// 译阅 TransRead · 阶段 4A 正式前端（零 npm 依赖）
//
// 结构：
//   - 书架：封面网格（封面走 trbook:// 协议）、译文进度、打开书籍
//   - 阅读器：iframe 加载 trbook:// 协议渲染的章节视图（Rust 端注入译文/主题/分页 JS）
//   - 通信：iframe → 父页面 postMessage({source:'transread', type, ...})；
//           父页面 → iframe postMessage({source:'transread-host', cmd, ...})（见 tr-epub/src/view.rs）
//   - 侧栏：目录 / 书签 / 批注 / 翻译（同一时刻只显示一个）
//   - 持久化：偏好 localStorage；进度/账本/书签/批注/译文落盘由 Rust 端完成（与 Swift 版同格式）

(function () {
  "use strict";

  // ---------------------------------------------------------------------------
  // Tauri 桥（非 Tauri 环境降级，便于直接用浏览器查看页面布局）
  // ---------------------------------------------------------------------------

  const tauri = window.__TAURI__ || {};
  const invoke = tauri.core && tauri.core.invoke
    ? tauri.core.invoke.bind(tauri.core)
    : async () => { throw new Error("非 Tauri 环境，无法调用后端命令"); };
  const listen = tauri.event && tauri.event.listen
    ? tauri.event.listen.bind(tauri.event)
    : async () => () => {};
  const dialogApi = tauri.dialog || null; // tauri-plugin-dialog（阶段 4B 导入/导出文件对话框）

  const $ = (id) => document.getElementById(id);

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) node.textContent = text;
    return node;
  }

  // ---------------------------------------------------------------------------
  // 常量 / 状态
  // ---------------------------------------------------------------------------

  const PREFS_KEY = "transread.prefs.v1";
  const THEME_ORDER = ["follow", "light", "dark"];
  const THEME_LABELS = { follow: "跟随", light: "浅色", dark: "深色" };
  const MODE_ORDER = ["original", "bilingual", "translated"];
  const COLOR_LABELS = { yellow: "黄", green: "绿", blue: "蓝", pink: "粉" };
  const PANEL_IDS = { toc: "toc-panel", bookmarks: "bookmarks-panel", marks: "marks-panel", translate: "translate-panel" };
  const PANEL_BUTTONS = { toc: "btn-toc", bookmarks: "btn-bookmarks", marks: "btn-marks", translate: "btn-translate" };
  const DEFAULT_PREFS = { displayMode: "bilingual", fontScale: 1.0, pageLayout: "single", readingTheme: "follow" };

  const state = {
    appInfo: null,           // { libraryRoot, protocolBase, appVersion }
    books: [],               // BookDto[]
    book: null,              // OpenBookDto
    chapterIndex: 0,
    prefs: Object.assign({}, DEFAULT_PREFS),
    pages: { total: 1, current: 1, anchor: -1 },
    bookPages: { total: 0, estimated: false },
    savedPages: {},          // 章 href -> 页码（1-based，内存级）
    pendingLinkJump: null,   // { chapter, anchor }
    pendingAnchor: null,     // { chapter_href, paragraph_index }
    annotations: [],         // Annotation[]
    bookmarks: { schema: 1, bookmarks: [] },
    selection: null,         // { text, prefix, suffix }
    translating: false,
    importing: false,
    panel: null,
    iframeReady: false,
    lastRenderHref: null,
    lastAutoAnchorKey: ""
  };

  let renderSeq = 0;
  let toastTimer = null;

  // ---------------------------------------------------------------------------
  // 基础工具
  // ---------------------------------------------------------------------------

  function showToast(message) {
    const toast = $("toast");
    toast.textContent = message;
    toast.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { toast.hidden = true; }, 3000);
  }

  function chapterHref() {
    if (!state.book) return "";
    const ch = state.book.chapters[state.chapterIndex];
    return ch ? ch.href : "";
  }

  function chapterDisplayName(index) {
    if (!state.book) return "";
    const ch = state.book.chapters[index];
    if (!ch) return "";
    return ch.displayName || `第 ${index + 1} 章`;
  }

  function postToFrame(msg) {
    const frame = $("book-frame");
    if (!frame || !frame.contentWindow) return;
    try {
      frame.contentWindow.postMessage(Object.assign({ source: "transread-host" }, msg), "*");
    } catch (_) { /* iframe 尚未就绪时忽略 */ }
  }

  // ---------------------------------------------------------------------------
  // 偏好持久化
  // ---------------------------------------------------------------------------

  function loadPrefs() {
    let saved = {};
    try { saved = JSON.parse(localStorage.getItem(PREFS_KEY) || "{}") || {}; } catch (_) { saved = {}; }
    const p = Object.assign({}, DEFAULT_PREFS, saved);
    if (MODE_ORDER.indexOf(p.displayMode) < 0) p.displayMode = DEFAULT_PREFS.displayMode;
    if (["single", "dual"].indexOf(p.pageLayout) < 0) p.pageLayout = DEFAULT_PREFS.pageLayout;
    if (THEME_ORDER.indexOf(p.readingTheme) < 0) p.readingTheme = DEFAULT_PREFS.readingTheme;
    const fs = Number(p.fontScale);
    p.fontScale = Math.min(1.6, Math.max(0.8, isFinite(fs) ? fs : 1.0));
    state.prefs = p;
  }

  function savePrefs() {
    try { localStorage.setItem(PREFS_KEY, JSON.stringify(state.prefs)); } catch (_) {}
  }

  // ---------------------------------------------------------------------------
  // 书架
  // ---------------------------------------------------------------------------

  async function loadShelf() {
    try {
      state.books = await invoke("list_books");
    } catch (err) {
      state.books = [];
      showToast("读取书架失败：" + err);
    }
    renderShelf();
  }

  // ---------------------------------------------------------------------------
  // 导入 / 导出（阶段 4B；文件对话框走 tauri-plugin-dialog）
  // ---------------------------------------------------------------------------

  function ensureDialog() {
    if (!dialogApi) {
      showToast("当前环境没有文件对话框能力（需 tauri-plugin-dialog）");
      return false;
    }
    return true;
  }

  async function importEpub() {
    if (!ensureDialog() || state.importing) return;
    let path = null;
    try {
      path = await dialogApi.open({
        multiple: false,
        title: "选择 EPUB 文件",
        filters: [{ name: "EPUB", extensions: ["epub"] }]
      });
    } catch (_) { return; } // 用户取消或对话框失败
    if (!path || typeof path !== "string") return;
    state.importing = true;
    try {
      const out = await invoke("import_book", { sourcePath: path });
      if (out.duplicated) {
        showToast(`《${out.book.title}》已在书架中，未重复导入`);
      } else {
        showToast(`已导入《${out.book.title}》`);
      }
      await loadShelf();
      await openBook(out.book.id);
    } catch (err) {
      showToast("导入失败：" + err);
    } finally {
      state.importing = false;
    }
  }

  async function exportCurrentBook() {
    if (!state.book || !ensureDialog()) return;
    const modeLabel = state.prefs.displayMode === "translated" ? "译文" : "双语";
    const title = state.book.book.title || "未命名";
    let dest = null;
    try {
      dest = await dialogApi.save({
        title: "导出 EPUB",
        defaultPath: `${title}-${modeLabel}.epub`,
        filters: [{ name: "EPUB", extensions: ["epub"] }]
      });
    } catch (_) { return; }
    if (!dest || typeof dest !== "string") return;
    try {
      const ret = await invoke("export_book", {
        bookId: state.book.book.id,
        mode: state.prefs.displayMode,
        dest
      });
      const name = String(ret).split(/[\\/]/).pop();
      showToast(`已导出：${name}`);
    } catch (err) {
      showToast("导出失败：" + err);
    }
  }

  function renderShelf() {
    const grid = $("shelf");
    grid.innerHTML = "";
    const books = state.books || [];
    $("book-count").textContent = books.length ? `共 ${books.length} 本` : "";
    $("empty-state").hidden = books.length !== 0;
    grid.hidden = books.length === 0;
    for (const book of books) grid.appendChild(shelfCard(book));
  }

  function coverUrl(book) {
    if (!book.coverHref) return null;
    const base = state.appInfo ? state.appInfo.protocolBase : "trbook://localhost";
    const rel = String(book.coverHref).split("/").map(encodeURIComponent).join("/");
    return `${base}/book/${encodeURIComponent(book.id)}/raw/${rel}`;
  }

  function coverFallback(book) {
    const fb = el("div", "cover-fallback");
    fb.appendChild(el("span", "cover-initial", String(book.title || "?").trim().slice(0, 1)));
    return fb;
  }

  function shelfCard(book) {
    const card = el("button", "book-card");
    card.type = "button";
    card.title = book.title || "(无标题)";

    const cover = el("div", "book-cover");
    const url = coverUrl(book);
    if (url) {
      const img = document.createElement("img");
      img.className = "book-cover-img";
      img.alt = "";
      img.draggable = false;
      img.src = url;
      img.addEventListener("error", () => {
        img.remove();
        cover.classList.add("no-cover");
        cover.appendChild(coverFallback(book));
      });
      cover.appendChild(img);
    } else {
      cover.classList.add("no-cover");
      cover.appendChild(coverFallback(book));
    }
    cover.appendChild(el("span", "book-spine"));
    if (typeof book.currentChapter === "number" && book.currentChapter > 0) {
      const total = Array.isArray(book.chapters) ? book.chapters.length : 0;
      cover.appendChild(el("span", "book-badge", `读到 ${Math.min(book.currentChapter + 1, Math.max(total, 1))}/${total || "?"}`));
    }

    const info = el("div", "book-info");
    info.appendChild(el("div", "book-title", book.title || "(无标题)"));
    info.appendChild(el("div", "book-author", book.author || "未知作者"));
    const chapterCount = Array.isArray(book.chapters) ? book.chapters.length : 0;
    const translated = book.translatedCount || 0;
    info.appendChild(el("div", "book-progress", `${chapterCount} 章 · ${translated > 0 ? "已译 " + translated + " 段" : "未翻译"}`));

    card.appendChild(cover);
    card.appendChild(info);
    card.addEventListener("click", () => openBook(book.id));
    return card;
  }

  // ---------------------------------------------------------------------------
  // 打开 / 关闭书籍
  // ---------------------------------------------------------------------------

  async function openBook(bookId) {
    let data;
    try {
      data = await invoke("open_book", { bookId });
    } catch (err) {
      showToast("打开书籍失败：" + err);
      return;
    }
    state.book = data;
    const max = data.chapters.length - 1;
    state.chapterIndex = Math.min(Math.max(Number(data.currentChapter) || 0, 0), Math.max(max, 0));
    state.savedPages = {};
    state.pendingAnchor = null;
    state.pendingLinkJump = null;
    state.selection = null;
    state.pages = { total: 1, current: 1, anchor: -1 };
    state.bookPages = { total: 0, estimated: false };
    state.lastRenderHref = null;
    state.lastAutoAnchorKey = "";
    state.iframeReady = false;
    hideSelectionBar();
    hidePanel();

    await loadChapterMeta();
    showReader();
    updateReaderChrome();
    renderChapter();
  }

  async function loadChapterMeta() {
    if (!state.book) return;
    const bookId = state.book.book.id;
    try {
      const file = await invoke("get_bookmarks", { bookId });
      state.bookmarks = file && Array.isArray(file.bookmarks) ? file : { schema: 1, bookmarks: [] };
    } catch (_) {
      state.bookmarks = { schema: 1, bookmarks: [] };
    }
    try {
      const file = await invoke("get_annotations", { bookId });
      state.annotations = file && Array.isArray(file.items) ? file.items : [];
    } catch (_) {
      state.annotations = [];
    }
    renderBookmarksPanel();
    renderMarksPanel();
  }

  function closeBook() {
    hidePanel();
    hideSelectionBar();
    state.book = null;
    state.chapterIndex = 0;
    state.annotations = [];
    state.bookmarks = { schema: 1, bookmarks: [] };
    state.bookPages = { total: 0, estimated: false };
    state.pages = { total: 1, current: 1, anchor: -1 };
    state.selection = null;
    state.lastRenderHref = null;
    state.pendingAnchor = null;
    state.pendingLinkJump = null;
    state.iframeReady = false;
    $("book-frame").src = "about:blank";
    showShelf();
    loadShelf();
  }

  function showShelf() {
    $("reader-view").hidden = true;
    $("shelf-view").hidden = false;
    document.body.classList.remove("in-reader");
  }

  function showReader() {
    $("shelf-view").hidden = true;
    $("reader-view").hidden = false;
    document.body.classList.add("in-reader");
  }

  // ---------------------------------------------------------------------------
  // 章节渲染（iframe → trbook:// 协议）
  // ---------------------------------------------------------------------------

  function computeRestore(href, opts, anchorOverride) {
    const auto = (state.bookmarks.bookmarks || []).find((b) => b.kind === "auto");
    let initialPage = state.savedPages[href] || 0;
    let anchorIndex = -1;
    let linkAnchor = "";
    if (state.pendingLinkJump && state.pendingLinkJump.chapter === state.chapterIndex) {
      linkAnchor = state.pendingLinkJump.anchor || "";
      state.pendingLinkJump = null;
      initialPage = 0;
      anchorIndex = -1;
    } else if (state.pendingAnchor && state.pendingAnchor.chapter_href === href) {
      anchorIndex = state.pendingAnchor.paragraph_index;
      state.pendingAnchor = null;
    } else if (opts.preserveAnchor && anchorOverride >= 0) {
      anchorIndex = anchorOverride;
    } else if (auto && auto.anchor && auto.anchor.chapter_href === href) {
      anchorIndex = auto.anchor.paragraph_index;
    }
    return { initialPage, anchorIndex, linkAnchor };
  }

  function buildViewUrl(restore) {
    const base = state.appInfo ? state.appInfo.protocolBase : "trbook://localhost";
    const p = state.prefs;
    renderSeq += 1;
    const qs = [
      "v=" + renderSeq,
      "mode=" + encodeURIComponent(p.displayMode),
      "fs=" + encodeURIComponent(p.fontScale.toFixed(2)),
      "paged=1",
      "dual=" + (p.pageLayout === "dual" ? "1" : "0"),
      "theme=" + encodeURIComponent(p.readingTheme),
      "page=" + (restore.initialPage || 0),
      "anchor=" + (restore.anchorIndex >= 0 ? restore.anchorIndex : -1),
      "link=" + encodeURIComponent(restore.linkAnchor || "")
    ].join("&");
    return `${base}/book/${encodeURIComponent(state.book.book.id)}/view/${state.chapterIndex}?${qs}`;
  }

  function renderChapter(opts) {
    opts = opts || {};
    if (!state.book) return;
    const chapters = state.book.chapters || [];
    const chapter = chapters[state.chapterIndex];
    if (!chapter) return;

    const anchorBefore = state.pages.anchor;
    // 重载前记住当前章页码（布局切换除外：布局切换按段锚点定位）
    if (!opts.preserveAnchor && state.lastRenderHref && state.pages.total > 1) {
      state.savedPages[state.lastRenderHref] = state.pages.current;
    }

    const restore = computeRestore(chapter.href, opts, anchorBefore);
    const url = buildViewUrl(restore);

    state.iframeReady = false;
    state.selection = null;
    hideSelectionBar();
    state.pages = { total: 1, current: 1, anchor: -1 };
    state.lastRenderHref = chapter.href;
    $("book-frame").src = url;
    applyStageTheme();
    updateReaderChrome();
  }

  function setChapter(index) {
    if (!state.book) return;
    if (index < 0 || index >= state.book.chapters.length) return;
    state.chapterIndex = index;
    state.book.currentChapter = index;
    const shelfBook = (state.books || []).find((b) => b.id === state.book.book.id);
    if (shelfBook) shelfBook.currentChapter = index;
    invoke("set_current_chapter", { bookId: state.book.book.id, chapterIndex: index }).catch(() => {});
    renderChapter();
    updateReaderChrome();
    if (state.panel === "toc") renderToc();
  }

  // ---------------------------------------------------------------------------
  // 阅读器外框刷新
  // ---------------------------------------------------------------------------

  function updateReaderChrome() {
    const p = state.prefs;
    document.querySelectorAll("#seg-mode button").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.mode === p.displayMode);
    });
    $("font-scale-label").textContent = Math.round(p.fontScale * 100) + "%";
    $("btn-layout").textContent = p.pageLayout === "dual" ? "双页" : "单页";
    $("btn-theme").textContent = THEME_LABELS[p.readingTheme] || "跟随";

    const book = state.book;
    const footer = $("page-footer");
    if (!book) {
      footer.hidden = true;
      return;
    }
    $("reader-book-title").textContent = book.book.title || "(无标题)";
    const ch = book.chapters[state.chapterIndex];
    $("reader-chapter-name").textContent = ch ? "· " + (ch.displayName || "第 " + (state.chapterIndex + 1) + " 章") : "";

    footer.hidden = false;
    const pgs = state.pages;
    $("pf-pages").textContent = `${pgs.current} / ${pgs.total}`;
    $("pf-bookpages").textContent = state.bookPages.total > 0
      ? `· 全书${state.bookPages.estimated ? "约 " : " "}${state.bookPages.total} 页`
      : "";
    $("pf-chapter").textContent = `· 第 ${state.chapterIndex + 1}/${book.chapters.length} 章`;
    const ratio = pgs.total > 1 ? (pgs.current - 1) / (pgs.total - 1) : 1;
    $("page-footer-fill").style.width = Math.max(4, ratio * 100) + "%";
  }

  function applyStageTheme() {
    const stage = $("reader-stage");
    if (!stage) return;
    let effective = state.prefs.readingTheme;
    if (effective === "follow") {
      effective = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
    }
    stage.classList.toggle("reading-dark", effective === "dark");
    stage.classList.toggle("reading-light", effective === "light");
  }

  // ---------------------------------------------------------------------------
  // iframe 消息（视图 → 宿主）
  // ---------------------------------------------------------------------------

  function onFrameMessage(ev) {
    const frame = $("book-frame");
    if (!frame || ev.source !== frame.contentWindow) return;
    const d = ev.data;
    if (!d || d.source !== "transread") return;
    switch (d.type) {
      case "pages": handlePages(d); break;
      case "boundary": handleBoundary(d.dir); break;
      case "link": handleInternalLink(Number(d.chapter), d.anchor || ""); break;
      case "external": handleExternalLink(d.url); break;
      case "select": handleSelection(d); break;
      case "mark": handleMarkTap(d.id); break;
      case "ready": state.iframeReady = true; break;
      default: break;
    }
  }

  function handlePages(d) {
    const total = Math.max(1, Number(d.total) || 1);
    const current = Math.min(Math.max(Number(d.current) || 1, 1), total);
    const anchor = typeof d.anchor === "number" ? d.anchor : -1;
    state.pages = { total, current, anchor };
    updateReaderChrome();
    recordBookPages(total);
    recordAutoBookmark(anchor, current, total);
  }

  async function recordBookPages(total) {
    if (!state.book || total <= 0) return;
    const bookId = state.book.book.id;
    const chapter = state.book.chapters[state.chapterIndex];
    if (!chapter) return;
    const p = state.prefs;
    try {
      const dto = await invoke("record_book_pages", {
        bookId,
        fontScale: p.fontScale,
        dualPage: p.pageLayout === "dual",
        mode: p.displayMode,
        chapterHref: chapter.href,
        pages: total
      });
      if (!state.book || state.book.book.id !== bookId) return;
      state.bookPages = { total: dto.total, estimated: dto.estimated };
      updateReaderChrome();
    } catch (_) { /* 页数账本失败不影响阅读 */ }
  }

  function recordAutoBookmark(anchor, page, total) {
    if (!state.book || anchor < 0) return;
    const href = chapterHref();
    if (!href) return;
    const key = href + "#" + anchor;
    if (key === state.lastAutoAnchorKey) return;
    state.lastAutoAnchorKey = key;
    invoke("add_bookmark", {
      bookId: state.book.book.id,
      input: {
        kind: "auto",
        chapterIndex: state.chapterIndex,
        paragraphIndex: anchor,
        pageSnapshot: page,
        totalPagesSnapshot: total,
        note: ""
      }
    }).then((file) => {
      state.bookmarks = file && Array.isArray(file.bookmarks) ? file : state.bookmarks;
      if (state.panel === "bookmarks") renderBookmarksPanel();
    }).catch(() => {});
  }

  function handleBoundary(dir) {
    if (!state.book) return;
    const cur = state.chapterIndex;
    const next = cur + (dir === "next" ? 1 : -1);
    if (next < 0 || next >= state.book.chapters.length) return;
    const curHref = chapterHref();
    if (dir === "prev") {
      if (state.pages.total > 1) state.savedPages[curHref] = state.pages.current;
    } else {
      const nextHref = state.book.chapters[next].href;
      delete state.savedPages[nextHref];
    }
    state.pages = { total: 1, current: 1, anchor: -1 };
    setChapter(next);
  }

  function handleInternalLink(chapter, anchor) {
    if (!state.book) return;
    if (chapter === state.chapterIndex) {
      if (!anchor) return;
      postToFrame({ cmd: "page", action: "gotoElement", args: [anchor] });
      return;
    }
    if (chapter < 0 || chapter >= state.book.chapters.length) return;
    state.pendingLinkJump = { chapter, anchor: anchor || "" };
    setChapter(chapter);
  }

  function handleExternalLink(raw) {
    if (!raw) return;
    const url = String(raw);
    if (!/^(https?:|mailto:)/i.test(url)) return;
    try {
      const w = window.open(url, "_blank", "noopener,noreferrer");
      if (!w) showToast("已拦截外链：" + url);
    } catch (_) {
      showToast("已拦截外链：" + url);
    }
  }

  // ---------------------------------------------------------------------------
  // 选区浮条（划线 / 笔记 / 取消）
  // ---------------------------------------------------------------------------

  function handleSelection(d) {
    const text = String(d.text || "").trim();
    if (text.length < 2) return;
    state.selection = { text, prefix: String(d.prefix || ""), suffix: String(d.suffix || "") };
    $("selection-bar").hidden = false;
  }

  function hideSelectionBar() {
    const bar = $("selection-bar");
    if (bar) bar.hidden = true;
  }

  function cancelSelection() {
    state.selection = null;
    hideSelectionBar();
    postToFrame({ cmd: "clearSelection" });
  }

  function chapterHighlights() {
    if (!state.book) return [];
    const href = chapterHref();
    return (state.annotations || [])
      .filter((a) => a.chapterHref === href)
      .map((a) => ({ id: a.id, text: a.text, prefix: a.prefix, suffix: a.suffix, color: a.color }));
  }

  function applyHighlightsToFrame() {
    if (!state.iframeReady || !state.book) return;
    postToFrame({ cmd: "applyHighlights", list: chapterHighlights() });
  }

  async function addHighlight(color, withNote) {
    const sel = state.selection;
    if (!state.book || !sel) return;
    const chapterHref = chapterHref();
    state.selection = null;
    hideSelectionBar();
    try {
      const file = await invoke("add_annotation", {
        bookId: state.book.book.id,
        input: {
          chapterHref,
          text: sel.text,
          prefix: sel.prefix || "",
          suffix: sel.suffix || "",
          color,
          note: ""
        }
      });
      state.annotations = file && Array.isArray(file.items) ? file.items : [];
      applyHighlightsToFrame();
      renderMarksPanel();
      postToFrame({ cmd: "clearSelection" });
      if (withNote) {
        showPanel("marks");
        showToast("已添加划线，可在右侧填写笔记");
      } else {
        showToast("已添加划线");
      }
    } catch (err) {
      showToast("添加批注失败：" + err);
    }
  }

  function handleMarkTap(id) {
    if (!id || !state.book) return;
    const ann = (state.annotations || []).find((a) => a.id === id);
    if (!ann) return;
    showPanel("marks");
    showToast("已打开批注面板");
  }

  // ---------------------------------------------------------------------------
  // 批注操作
  // ---------------------------------------------------------------------------

  async function annotationsCall(promise, okMessage) {
    try {
      const file = await promise;
      state.annotations = file && Array.isArray(file.items) ? file.items : [];
      renderMarksPanel();
      applyHighlightsToFrame();
      if (okMessage) showToast(okMessage);
    } catch (err) {
      showToast("操作失败：" + err);
    }
  }

  function changeAnnotationColor(id, color) {
    if (!state.book) return;
    annotationsCall(invoke("set_annotation_color", { bookId: state.book.book.id, id, color }), "已改色");
  }

  function saveAnnotationNote(id, note) {
    if (!state.book) return;
    annotationsCall(invoke("update_annotation_note", { bookId: state.book.book.id, id, note }), "笔记已保存");
  }

  function removeAnnotation(id) {
    if (!state.book) return;
    annotationsCall(invoke("delete_annotation", { bookId: state.book.book.id, id }), "已删除");
  }

  function jumpToAnnotation(ann) {
    if (!state.book) return;
    const idx = state.book.chapters.findIndex((c) => c.href === ann.chapterHref);
    if (idx < 0) return;
    const sameChapter = idx === state.chapterIndex;
    if (!sameChapter) setChapter(idx);
    hidePanel();
    if (sameChapter && state.iframeReady) {
      postToFrame({ cmd: "scrollToMark", id: ann.id });
    }
  }

  function renderMarksPanel() {
    const list = $("marks-list");
    list.innerHTML = "";
    if (!state.book) return;
    const items = (state.annotations || []).slice();
    if (items.length === 0) {
      list.appendChild(el("p", "side-empty", "还没有划线或笔记。在正文中选中文字，即可添加划线或笔记。"));
      return;
    }
    const chapters = state.book.chapters || [];
    const hrefToIndex = {};
    chapters.forEach((c, i) => { hrefToIndex[c.href] = i; });
    items.sort((a, b) => (b.createdAt || 0) - (a.createdAt || 0));
    for (const ann of items) {
      const card = el("div", "mark-card");
      const head = el("div", "mark-head");
      head.appendChild(el("span", "mark-dot mark-" + ann.color));
      const idx = hrefToIndex[ann.chapterHref];
      head.appendChild(el("span", "mark-where", idx !== undefined ? chapters[idx].displayName : ann.chapterHref));
      card.appendChild(head);

      card.appendChild(el("div", "mark-text", "“" + (ann.text || "") + "”"));

      const colors = el("div", "mark-colors");
      ["yellow", "green", "blue", "pink"].forEach((c) => {
        const b = el("button", "swatch swatch-sm swatch-" + c + (ann.color === c ? " active" : ""));
        b.type = "button";
        b.title = "改为" + COLOR_LABELS[c];
        b.setAttribute("aria-label", "改为" + COLOR_LABELS[c]);
        b.addEventListener("click", () => changeAnnotationColor(ann.id, c));
        colors.appendChild(b);
      });
      card.appendChild(colors);

      const note = el("textarea", "mark-note");
      note.value = ann.note || "";
      note.placeholder = "写笔记…";
      note.rows = 2;
      card.appendChild(note);

      const actions = el("div", "mark-actions");
      const save = el("button", "link-btn", "保存笔记");
      save.type = "button";
      save.addEventListener("click", () => saveAnnotationNote(ann.id, note.value));
      actions.appendChild(save);
      const jump = el("button", "link-btn", "定位");
      jump.type = "button";
      jump.disabled = idx === undefined;
      jump.addEventListener("click", () => jumpToAnnotation(ann));
      actions.appendChild(jump);
      const del = el("button", "link-btn danger", "删除");
      del.type = "button";
      del.addEventListener("click", () => removeAnnotation(ann.id));
      actions.appendChild(del);
      card.appendChild(actions);
      list.appendChild(card);
    }
  }

  // ---------------------------------------------------------------------------
  // 书签
  // ---------------------------------------------------------------------------

  function addManualBookmark() {
    if (!state.book) return;
    const anchor = state.pages.anchor;
    if (anchor < 0) {
      showToast("当前页没有可用的段落锚点（页面尚未就绪）");
      return;
    }
    invoke("add_bookmark", {
      bookId: state.book.book.id,
      input: {
        kind: "manual",
        chapterIndex: state.chapterIndex,
        paragraphIndex: anchor,
        pageSnapshot: state.pages.current,
        totalPagesSnapshot: state.pages.total,
        note: ""
      }
    }).then((file) => {
      state.bookmarks = file && Array.isArray(file.bookmarks) ? file : state.bookmarks;
      if (state.panel === "bookmarks") renderBookmarksPanel();
      showToast(`已添加书签：第 ${state.chapterIndex + 1} 章第 ${state.pages.current} 页`);
    }).catch((err) => showToast("添加书签失败：" + err));
  }

  function removeBookmark(id) {
    if (!state.book) return;
    invoke("delete_bookmark", { bookId: state.book.book.id, bookmarkId: id })
      .then((file) => {
        state.bookmarks = file && Array.isArray(file.bookmarks) ? file : { schema: 1, bookmarks: [] };
        renderBookmarksPanel();
        showToast("已删除书签");
      })
      .catch((err) => showToast("删除书签失败：" + err));
  }

  function jumpToBookmark(bm) {
    if (!state.book || !bm.anchor) return;
    const idx = state.book.chapters.findIndex((c) => c.href === bm.anchor.chapter_href);
    if (idx < 0) return;
    if (idx === state.chapterIndex) {
      postToFrame({ cmd: "page", action: "gotoAnchor", args: [bm.anchor.paragraph_index] });
      hidePanel();
    } else {
      state.pendingAnchor = {
        chapter_href: bm.anchor.chapter_href,
        paragraph_index: bm.anchor.paragraph_index
      };
      hidePanel();
      setChapter(idx);
    }
  }

  function renderBookmarksPanel() {
    const list = $("bookmarks-list");
    list.innerHTML = "";
    if (!state.book) return;
    const all = (state.bookmarks && state.bookmarks.bookmarks) || [];
    const auto = all.find((b) => b.kind === "auto");
    const manuals = all.filter((b) => b.kind === "manual").sort((a, b) => (b.created_at || 0) - (a.created_at || 0));
    if (!auto && manuals.length === 0) {
      list.appendChild(el("p", "side-empty", "还没有书签。翻到某一页时点击「＋书签」即可标记。"));
      return;
    }
    const chapters = state.book.chapters || [];
    const hrefToIndex = {};
    chapters.forEach((c, i) => { hrefToIndex[c.href] = i; });

    const addRow = (bm, isAuto) => {
      const row = el("div", "bm-card");
      const head = el("div", "bm-head");
      head.appendChild(el("span", "bm-kind" + (isAuto ? " auto" : ""), isAuto ? "自动书签" : "书签"));
      const idx = bm.anchor ? hrefToIndex[bm.anchor.chapter_href] : undefined;
      const where = idx !== undefined
        ? `第 ${idx + 1} 章 · 第 ${(bm.anchor.page_snapshot || 1)} 页`
        : "未知章节";
      head.appendChild(el("span", "bm-where", where));
      row.appendChild(head);
      const note = bm.note || (idx !== undefined ? chapters[idx].displayName : "");
      if (note) row.appendChild(el("div", "bm-note", note));
      const actions = el("div", "bm-actions");
      const jump = el("button", "link-btn", "跳转");
      jump.type = "button";
      jump.disabled = idx === undefined;
      jump.addEventListener("click", () => jumpToBookmark(bm));
      actions.appendChild(jump);
      if (!isAuto) {
        const del = el("button", "link-btn danger", "删除");
        del.type = "button";
        del.addEventListener("click", () => removeBookmark(bm.id));
        actions.appendChild(del);
      }
      row.appendChild(actions);
      list.appendChild(row);
    };
    if (auto) addRow(auto, true);
    for (const bm of manuals) addRow(bm, false);
  }

  // ---------------------------------------------------------------------------
  // 目录
  // ---------------------------------------------------------------------------

  function renderToc() {
    const list = $("toc-list");
    list.innerHTML = "";
    if (!state.book) return;
    const translated = state.book.translatedByChapter || {};
    state.book.chapters.forEach((ch, i) => {
      const row = el("button", "toc-item" + (i === state.chapterIndex ? " active" : ""));
      row.type = "button";
      row.appendChild(el("span", "toc-index", String(i + 1)));
      row.appendChild(el("span", "toc-name", ch.displayName || `第 ${i + 1} 章`));
      const count = translated[ch.href] || 0;
      if (count > 0) row.appendChild(el("span", "toc-tr", "译 " + count));
      row.addEventListener("click", () => {
        if (i !== state.chapterIndex) setChapter(i);
        hidePanel();
      });
      list.appendChild(row);
    });
  }

  // ---------------------------------------------------------------------------
  // 侧栏切换
  // ---------------------------------------------------------------------------

  function showPanel(name) {
    if (!PANEL_IDS[name]) return;
    state.panel = name;
    for (const key of Object.keys(PANEL_IDS)) {
      $(PANEL_IDS[key]).hidden = key !== name;
      $(PANEL_BUTTONS[key]).classList.toggle("active", key === name);
    }
    if (name === "toc") renderToc();
    if (name === "bookmarks") renderBookmarksPanel();
    if (name === "marks") renderMarksPanel();
  }

  function hidePanel() {
    state.panel = null;
    for (const key of Object.keys(PANEL_IDS)) {
      $(PANEL_IDS[key]).hidden = true;
      $(PANEL_BUTTONS[key]).classList.remove("active");
    }
  }

  function togglePanel(name) {
    if (state.panel === name) hidePanel();
    else showPanel(name);
  }

  // ---------------------------------------------------------------------------
  // 工具栏行为
  // ---------------------------------------------------------------------------

  function setMode(mode) {
    if (MODE_ORDER.indexOf(mode) < 0) return;
    if (state.prefs.displayMode === mode) return;
    state.prefs.displayMode = mode;
    savePrefs();
    updateReaderChrome();
    if (state.book) renderChapter();
  }

  function changeFont(delta) {
    const next = Math.min(1.6, Math.max(0.8, Math.round((state.prefs.fontScale + delta) * 10) / 10));
    if (next === state.prefs.fontScale) return;
    state.prefs.fontScale = next;
    savePrefs();
    updateReaderChrome();
    if (state.book) renderChapter();
  }

  function toggleLayout() {
    state.prefs.pageLayout = state.prefs.pageLayout === "dual" ? "single" : "dual";
    savePrefs();
    updateReaderChrome();
    if (state.book) renderChapter({ preserveAnchor: true });
  }

  function cycleTheme() {
    const i = THEME_ORDER.indexOf(state.prefs.readingTheme);
    state.prefs.readingTheme = THEME_ORDER[(i + 1) % THEME_ORDER.length];
    savePrefs();
    updateReaderChrome();
    applyStageTheme();
    if (state.book) renderChapter();
  }

  function pageCommand(action) {
    if (!state.book) return;
    postToFrame({ cmd: "page", action, args: [] });
  }

  // ---------------------------------------------------------------------------
  // 翻译面板（阶段 3C 接口沿用）
  // ---------------------------------------------------------------------------

  function setTranslating(on) {
    state.translating = !!on;
    $("translate-chapter").disabled = !!on;
    $("translate-book").disabled = !!on;
    $("cfg-save").disabled = !!on;
    $("translate-cancel").disabled = !on;
  }

  async function loadTranslateConfig() {
    try {
      const cfg = await invoke("get_translation_config");
      $("cfg-endpoint").value = cfg.endpoint || "";
      $("cfg-model").value = cfg.model || "";
      $("cfg-source").value = cfg.sourceLanguage || "auto";
      $("cfg-target").value = cfg.targetLanguage || "zh-CN";
      $("cfg-key").value = "";
      $("cfg-key").placeholder = cfg.hasKey ? "已保存（留空保持不变）" : "请输入 API Key";
    } catch (err) {
      showToast("读取翻译配置失败：" + err);
    }
  }

  async function saveTranslateConfig() {
    $("cfg-save").disabled = true;
    try {
      const saved = await invoke("save_translation_config", {
        input: {
          endpoint: $("cfg-endpoint").value.trim(),
          model: $("cfg-model").value.trim(),
          glossary: "",
          sourceLanguage: $("cfg-source").value.trim() || "auto",
          targetLanguage: $("cfg-target").value.trim() || "zh-CN",
          apiKey: $("cfg-key").value.trim()
        }
      });
      $("cfg-key").value = "";
      $("cfg-key").placeholder = saved.hasKey ? "已保存（留空保持不变）" : "请输入 API Key";
      showToast("翻译配置已保存");
    } catch (err) {
      showToast("保存配置失败：" + err);
    } finally {
      $("cfg-save").disabled = state.translating;
    }
  }

  async function testConnection() {
    $("test-result").textContent = "正在测试连通性…";
    $("cfg-test").disabled = true;
    try {
      const reply = await invoke("test_connection");
      $("test-result").textContent = "连通性测试通过：" + reply;
    } catch (err) {
      $("test-result").textContent = "连通性测试失败：" + err;
    } finally {
      $("cfg-test").disabled = false;
    }
  }

  async function startTranslate(wholeBook) {
    if (!state.book) {
      showToast("请先打开一本书");
      return;
    }
    setTranslating(true);
    $("progress-bar").style.width = "0%";
    $("translate-status").textContent = wholeBook ? "准备翻译全书…" : "准备翻译当前章…";
    try {
      await invoke("translate_book", {
        request: {
          bookId: state.book.book.id,
          chapterIndex: state.chapterIndex,
          wholeBook
        }
      });
    } catch (err) {
      setTranslating(false);
      $("translate-status").textContent = "无法开始翻译：" + err;
      showToast("无法开始翻译：" + err);
    }
  }

  async function cancelTranslate() {
    try {
      const cancelled = await invoke("cancel_translation");
      showToast(cancelled ? "已请求取消翻译" : "当前没有进行中的翻译");
    } catch (err) {
      showToast("取消失败：" + err);
    }
  }

  async function refreshBookProgress() {
    if (!state.book) return;
    try {
      const data = await invoke("open_book", { bookId: state.book.book.id });
      state.book.translatedByChapter = data.translatedByChapter || {};
      state.book.book.translatedCount = data.book.translatedCount || 0;
      if (state.panel === "toc") renderToc();
    } catch (_) {}
  }

  function handleTranslateProgress(payload) {
    if (!payload) return;
    const current = !!(state.book && payload.bookId === state.book.book.id);
    if (current) {
      if (payload.statusText && payload.kind !== "progress") {
        $("translate-status").textContent = payload.statusText;
      }
      if (typeof payload.progress === "number") {
        $("progress-bar").style.width = Math.max(0, Math.min(100, payload.progress * 100)) + "%";
      }
    }
    if (payload.kind === "done") {
      setTranslating(false);
      showToast(payload.statusText || "翻译完成");
      if (current) {
        $("progress-bar").style.width = "100%";
        if (state.prefs.displayMode !== "original") renderChapter();
        refreshBookProgress();
        loadShelf();
      }
    } else if (payload.kind === "cancelled") {
      setTranslating(false);
      showToast(payload.statusText || "已取消");
      if (current && state.prefs.displayMode !== "original") renderChapter();
    } else if (payload.kind === "failed") {
      setTranslating(false);
      const detail = payload.detail ? "（" + payload.detail + "）" : "";
      if (current) {
        $("translate-status").textContent = (payload.statusText || "翻译失败") + detail;
      }
      showToast(payload.statusText || "翻译失败");
    }
  }

  // ---------------------------------------------------------------------------
  // 事件绑定
  // ---------------------------------------------------------------------------

  function bindEvents() {
    $("refresh-shelf").addEventListener("click", loadShelf);
    $("refresh-shelf-2").addEventListener("click", loadShelf);
    $("import-book").addEventListener("click", importEpub);

    $("btn-back").addEventListener("click", closeBook);

    $("btn-toc").addEventListener("click", () => togglePanel("toc"));
    $("btn-bookmarks").addEventListener("click", () => togglePanel("bookmarks"));
    $("btn-marks").addEventListener("click", () => togglePanel("marks"));
    $("btn-translate").addEventListener("click", () => togglePanel("translate"));
    document.querySelectorAll("[data-close-panel]").forEach((b) => {
      b.addEventListener("click", hidePanel);
    });

    document.querySelectorAll("#seg-mode button").forEach((btn) => {
      btn.addEventListener("click", () => setMode(btn.dataset.mode));
    });

    $("btn-font-dec").addEventListener("click", () => changeFont(-0.1));
    $("btn-font-inc").addEventListener("click", () => changeFont(0.1));
    $("btn-layout").addEventListener("click", toggleLayout);
    $("btn-theme").addEventListener("click", cycleTheme);

    $("btn-bookmark").addEventListener("click", addManualBookmark);
    $("btn-export").addEventListener("click", exportCurrentBook);

    $("edge-prev").addEventListener("click", () => pageCommand("prev"));
    $("edge-next").addEventListener("click", () => pageCommand("next"));

    document.querySelectorAll("#selection-bar .swatch").forEach((b) => {
      b.addEventListener("click", () => addHighlight(b.dataset.color, false));
    });
    $("sel-note").addEventListener("click", () => addHighlight("yellow", true));
    $("sel-cancel").addEventListener("click", cancelSelection);

    $("cfg-save").addEventListener("click", saveTranslateConfig);
    $("cfg-test").addEventListener("click", testConnection);
    $("translate-chapter").addEventListener("click", () => startTranslate(false));
    $("translate-book").addEventListener("click", () => startTranslate(true));
    $("translate-cancel").addEventListener("click", cancelTranslate);

    window.addEventListener("message", onFrameMessage);
    window.addEventListener("keydown", handleKeydown);

    if (window.matchMedia) {
      const mq = window.matchMedia("(prefers-color-scheme: dark)");
      const onChange = () => { if (state.prefs.readingTheme === "follow") applyStageTheme(); };
      if (mq.addEventListener) mq.addEventListener("change", onChange);
      else if (mq.addListener) mq.addListener(onChange);
    }
  }

  function handleKeydown(e) {
    if ($("reader-view").hidden || !state.book) return;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const t = e.target;
    if (t && t.closest && t.closest("input, textarea, select, button")) return;
    if (e.key === "ArrowLeft" || e.key === "PageUp") {
      e.preventDefault();
      pageCommand("prev");
    } else if (e.key === "ArrowRight" || e.key === "PageDown" || e.key === " ") {
      e.preventDefault();
      pageCommand("next");
    }
  }

  // ---------------------------------------------------------------------------
  // 启动
  // ---------------------------------------------------------------------------

  async function boot() {
    loadPrefs();
    bindEvents();
    applyStageTheme();
    try {
      state.appInfo = await invoke("app_info");
    } catch (err) {
      console.warn("app_info 失败", err);
    }
    try {
      await listen("translate://progress", (event) => handleTranslateProgress(event.payload));
    } catch (_) {}
    setTranslating(false);
    loadTranslateConfig();
    await loadShelf();
    showShelf();
  }

  boot();
})();
