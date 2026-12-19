(function () {
  if (window.__rb_cosmetic_init) return;
  window.__rb_cosmetic_init = true;

  // 1. Нативная блокировка Web Push / Notification API внутри страницы.
  try {
    if (typeof window.Notification !== "undefined") {
      Object.defineProperty(window, "Notification", {
        configurable: true,
        value: {
          permission: "denied",
          requestPermission: function () {
            return Promise.resolve("denied");
          },
        },
      });
    }
  } catch (_) {}

  // 2. Восстановление прокрутки (снятие scroll-lock после скрытия куки-баннеров).
  function unlockScroll() {
    var html = document.documentElement;
    var body = document.body;
    if (html && getComputedStyle(html).overflowY === "hidden") {
      html.style.setProperty("overflow", "auto", "important");
    }
    if (body && getComputedStyle(body).overflowY === "hidden") {
      body.style.setProperty("overflow", "auto", "important");
    }
  }

  // 3. Применение переданных Rust CSS-правил (hide_selectors и :style(...)).
  window.__rb_apply_cosmetic = function (cssText) {
    if (!cssText) return;
    var style = document.getElementById("__rb_cosmetic_style");
    if (!style) {
      style = document.createElement("style");
      style.id = "__rb_cosmetic_style";
      (document.head || document.documentElement).appendChild(style);
    }
    style.textContent = cssText;
    unlockScroll();
  };

  // 4. Опциональный легкий темный режим сайтов.
  window.__rb_set_dark_mode = function (enabled) {
    var existing = document.getElementById("__rb_dark_style");
    if (!enabled) {
      if (existing) existing.remove();
      return;
    }
    if (existing) return;
    var s = document.createElement("style");
    s.id = "__rb_dark_style";
    s.textContent =
      "html { filter: invert(0.92) hue-rotate(180deg); background: #0b0c0e; }" +
      "img, video, picture, canvas, svg { filter: invert(1) hue-rotate(180deg); }";
    (document.head || document.documentElement).appendChild(s);
  };

  // 5. Легкий MutationObserver: отправляет новые классы и id в Rust.
  var seenClasses = new Set();
  var seenIds = new Set();
  var timer = null;
  var pendingClasses = [];
  var pendingIds = [];

  function flush() {
    timer = null;
    if (!pendingClasses.length && !pendingIds.length) return;
    var payload = {
      __rb_cosmetic_classes: {
        url: location.href,
        classes: pendingClasses.splice(0, 128),
        ids: pendingIds.splice(0, 128),
      },
    };
    if (window.ipc && window.ipc.postMessage) {
      window.ipc.postMessage(JSON.stringify(payload));
    }
  }

  function scanNode(node) {
    if (!node || node.nodeType !== 1) return;
    if (node.id && !seenIds.has(node.id)) {
      seenIds.add(node.id);
      pendingIds.push(node.id);
    }
    if (node.classList && node.classList.length) {
      for (var i = 0; i < node.classList.length; i++) {
        var cls = node.classList[i];
        if (cls && !seenClasses.has(cls)) {
          seenClasses.add(cls);
          pendingClasses.push(cls);
        }
      }
    }
  }

  var observer = new MutationObserver(function (mutations) {
    for (var i = 0; i < mutations.length; i++) {
      var added = mutations[i].addedNodes;
      for (var j = 0; j < added.length; j++) {
        scanNode(added[j]);
      }
    }
    if ((pendingClasses.length || pendingIds.length) && timer === null) {
      timer = setTimeout(flush, 120);
    }
  });

  function startObserver() {
    if (!document.documentElement) return;
    observer.observe(document.documentElement, { childList: true, subtree: true });
    unlockScroll();
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", startObserver, { once: true });
  } else {
    startObserver();
  }
})();
