// zookeepr landing page: install tabs, copy buttons, scroll reveals, and the hero window's story loop.
// Everything pauses off-screen (IntersectionObserver); nothing moves under prefers-reduced-motion. The page is
// complete without this file.
(() => {
  "use strict";
  const $ = (s, el = document) => el.querySelector(s);
  const $$ = (s, el = document) => [...el.querySelectorAll(s)];
  const still = matchMedia("(prefers-reduced-motion: reduce)");

  // Install tabs: Windows or Linux, picked from the visitor's OS.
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
    const other = tabs.find((t) => t.tabIndex < 0);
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

  // The hero window: four scenes, each a data-s value (see style.css); only while it is on screen.
  const app = $(".app");
  const toast = $(".toast");
  const steps = $$(".step");
  const story = $(".steps");
  const SCENES = [4800, 5200, 4400, 5200];
  let scene = Number(app.dataset.s);
  let timer = 0;
  let visible = false;

  const lines = (s) => new Set($$(".rv", app).filter((el) => el.dataset.in.split(" ").includes(String(s))));

  // Shows scene `s`. What the last scene showed too stays as it is; the rest comes in.
  const enter = (s) => {
    app.classList.remove("first");
    const before = lines(scene);
    const now = lines(s);
    for (const el of $$(".rv", app)) if (!before.has(el) || !now.has(el)) el.classList.remove("shown");
    scene = s;
    app.dataset.s = String(s);
    // Next frame: the newly displayed lines start from their hidden state, then transition in.
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        if (scene === s) for (const el of now) el.classList.add("shown");
      }),
    );
    toast.classList.toggle("shown", s === 1);
    steps.forEach((st, i) => {
      st.classList.toggle("on", i === s);
      st.style.setProperty("--dur", `${SCENES[s]}ms`);
    });
  };

  const next = () => {
    const s = (scene + 1) % SCENES.length;
    if (s === 3) {
      // The reboot: the window goes dark for a moment, then comes back resumed.
      app.classList.add("off");
      timer = setTimeout(() => {
        app.classList.remove("off");
        enter(3);
        timer = setTimeout(next, SCENES[3]);
      }, 1200);
      return;
    }
    enter(s);
    timer = setTimeout(next, SCENES[s]);
  };

  const play = () => {
    if (timer || still.matches || !visible) return;
    app.classList.remove("paused");
    story.classList.add("run");
    timer = setTimeout(next, SCENES[scene]);
  };
  const stop = () => {
    clearTimeout(timer);
    timer = 0;
    app.classList.remove("off");
    app.classList.add("paused");
    story.classList.remove("run");
  };

  // Complete from the first look at it, before it plays and where it does not.
  app.classList.add("first");
  for (const el of lines(scene)) el.classList.add("shown");
  toast.classList.add("shown");
  new IntersectionObserver(
    ([e]) => {
      visible = e.isIntersecting;
      visible ? play() : stop();
    },
    { threshold: 0.25 },
  ).observe(app);
  still.addEventListener("change", () => (still.matches ? (stop(), enter(1)) : play()));
  document.addEventListener("visibilitychange", () => (document.hidden ? stop() : play()));
})();
