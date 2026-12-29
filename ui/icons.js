"use strict";
/* 線條圖示（28x28，currentColor），自繪。 */
(function () {
  const P = {
    menu: "M5 8h18M5 14h18M5 20h18",
    search: "M12.5 6a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM17.5 17.5 23 23",
    plusCircle: "M14 5a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM14 10v8M10 14h8",
    plus: "M14 6v16M6 14h16",
    more: "M7 14h.01M14 14h.01M21 14h.01",
    chevron: "M9 12l5 5 5-5",
    close: "M8 8l12 12M20 8 8 20",
    indicators: "M5 20l5-7 4 4 8-10M17 7h5v5",
    alarm: "M14 8a7.5 7.5 0 1 0 0 15 7.5 7.5 0 0 0 0-15zM14 11.5V16h4M5 9l4-3.5M23 9l-4-3.5",
    replay: "M13 8l-7 6 7 6zM22 8l-7 6 7 6z",
    undo: "M10 7l-4 4 4 4M6 11h10a5 5 0 0 1 5 5v3",
    redo: "M18 7l4 4-4 4M22 11H12a5 5 0 0 0-5 5v3",
    camera: "M5 10h4l2-3h6l2 3h4v11H5zM14 12.5a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
    cross: "M14 5v7M14 16v7M5 14h7M16 14h7",
    trendline: "M8 20 20 8M6.5 20a1.5 1.5 0 1 0 3 0 1.5 1.5 0 1 0-3 0M18.500 8a1.5 1.5 0 1 0 3 0 1.500 1.500 0 1 0-3 0",
    ray: "M8 20 23 5M6.500 20a1.500 1.500 0 1 0 3 0 1.500 1.500 0 1 0-3 0M13.500 13a1.500 1.500 0 1 0 3 0 1.500 1.500 0 1 0-3 0",
    hline: "M4 14h8M16 14h8M12.500 14a1.500 1.500 0 1 0 3 0 1.500 1.500 0 1 0-3 0",
    fib: "M5 7h18M5 12h18M5 16h18M5 21h18",
    rect: "M7 8h14v12H7zM5.500 8a1.500 1.500 0 1 0 3 0 1.500 1.500 0 1 0-3 0M19.500 20a1.500 1.500 0 1 0 3 0 1.500 1.500 0 1 0-3 0",
    trash: "M6 9h16M11 9V6h6v3M8 9l1 13h10l1-13M12 13v5M16 13v5",
    list: "M6 6h16v16H6zM10 11h8M10 14h8M10 17h8",
    play: "M10 7l11 7-11 7z",
    pause: "M10 7v14M18 7v14",
    step: "M8 7l9 7-9 7zM20 7v14",
    candles: "M9 5v4M9 19v4M6.500 9h5v10h-5zM19 7v3M19 17v4M16.500 10h5v7h-5z",
    ha: "M8 6v4M8 18v4M5.500 10h5v8h-5zM14 9h5v8h-5zM16.500 5v4M16.500 17v3M22 8v12",
    line: "M5 19l6-7 5 4 7-9",
    area: "M5 17l6-6 5 4 7-8v15H5z",
    layout1: "M6 7h16v14H6z",
    layout2: "M6 7h16v14H6zM14 7v14",
    layout4: "M6 7h16v14H6zM14 7v14M6 14h16",
    check: "M7 14l5 5 9-10",
    flag: "M8 6h12l-3 5 3 5H8zM8 6v17",
  };
  window.rvIcon = (name) =>
    `<svg class="ico" viewBox="0 0 28 28" width="28" height="28" fill="none" stroke="currentColor" stroke-width="${name === "more" ? 3 : 1.3}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${P[name] || ""}"/></svg>`;
  document.querySelectorAll("[data-icon]").forEach((el) => { el.innerHTML = window.rvIcon(el.dataset.icon); });
})();
