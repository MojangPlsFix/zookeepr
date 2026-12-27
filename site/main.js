// zookeepr landing page: install tabs, copy buttons and scroll reveals. The window is stage.js. The page is
// complete without either.
(() => {
  "use strict";
  const $ = (s, el = document) => el.querySelector(s);
  const $$ = (s, el = document) => [...el.querySelectorAll(s)];

  // Install tabs: Windows, Linux or the visitor's agent; the system is picked from the visitor's.
  const tabs = $$(".install-tabs button");
  const show = (os) => {
    for (const t of tabs) {
      t.setAttribute("aria-selected", String(t.dataset.os === os));
      t.tabIndex = t.dataset.os === os ? 0 : -1;
    }
    for (const c of $$(".cmd")) c.hidden = c.dataset.os !== os;
  };
  for (const t of tabs) t.addEventListener("click", () => show(t.dataset.os));
  $(".install-tabs").addEventListener("keydown", (e) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    const at = tabs.findIndex((t) => t.tabIndex === 0);
    const other = tabs[(at + (e.key === "ArrowRight" ? 1 : tabs.length - 1)) % tabs.length];
    show(other.dataset.os);
    other.focus();
  });
  show(/Windows/i.test(navigator.userAgent) ? "win" : "linux");

  // Copy buttons.
  for (const b of $$(".copy")) {
    b.addEventListener("click", async () => {
      const pre = b.parentElement.querySelector("pre").cloneNode(true);
      for (const x of pre.querySelectorAll(".p, .os")) x.remove();
      try {
        await navigator.clipboard.writeText(pre.textContent.trim());
      } catch {
        return;
      }
      b.dataset.copied = "";
      b.lastElementChild.textContent = "Copied";
      setTimeout(() => {
        delete b.dataset.copied;
        b.lastElementChild.textContent = "Copy";
      }, 1600);
    });
  }

  // Scroll reveals: once each.
  const reveal = new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        if (e.isIntersecting) {
          e.target.classList.add("in");
          reveal.unobserve(e.target);
        }
      }
    },
    { rootMargin: "0px 0px -8% 0px" },
  );
  for (const el of $$(".reveal")) reveal.observe(el);
})();
