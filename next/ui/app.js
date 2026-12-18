// 阶段 3B 最小 IPC 验证前端：只调用 tr-desktop 暴露的只读命令并展示返回。
// 阅读器分页 / 主题 / 翻译面板属于阶段 4，这里刻意不做。

const { invoke } = window.__TAURI__.core;

const shelfEl = document.getElementById("shelf");
const countEl = document.getElementById("book-count");
const emptyHintEl = document.getElementById("empty-hint");
const detailEl = document.getElementById("detail");
const placeholderEl = document.getElementById("detail-placeholder");
const toastEl = document.getElementById("toast");
const refreshBtn = document.getElementById("refresh");

let toastTimer = null;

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
  placeholderEl.hidden = true;
  detailEl.hidden = false;
  detailEl.innerHTML = "";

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

refreshBtn.addEventListener("click", loadShelf);
loadShelf();
