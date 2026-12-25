// zookeepr landing page: install tabs, copy buttons, scroll reveals, the hero window's story loop and the demo
// video. Everything pauses off-screen (IntersectionObserver); nothing moves under prefers-reduced-motion. The page is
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
  const SCENES = [4800, 5200, 4400, 5200];
  let scene = 1;
  let timer = 0;
  let visible = false;

  const enter = (s) => {
    scene = s;
    app.dataset.s = String(s);
    for (const el of $$(".rv", app)) el.classList.remove("shown");
    // Next frame: the newly displayed lines start from their hidden state, then transition in.
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        for (const el of $$(".rv", app)) if (el.offsetParent !== null) el.classList.add("shown");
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
      toast.classList.remove("shown");
      timer = setTimeout(() => {
        app.classList.remove("off");
        enter(3);
        timer = setTimeout(next, SCENES[3]);
      }, 900);
      return;
    }
    enter(s);
    timer = setTimeout(next, SCENES[s]);
  };

  const play = () => {
    if (timer || still.matches || !visible) return;
    app.classList.remove("paused");
    enter(0);
    timer = setTimeout(next, SCENES[0]);
  };
  const stop = () => {
    clearTimeout(timer);
    timer = 0;
    app.classList.add("paused");
  };

  if (still.matches) {
    // A still frame: scene 1, everything shown.
    enter(1);
  } else {
    new IntersectionObserver(
      ([e]) => {
        visible = e.isIntersecting;
        visible ? play() : stop();
      },
      { threshold: 0.25 },
    ).observe(app);
  }
  still.addEventListener("change", () => (still.matches ? (stop(), enter(1)) : play()));
  document.addEventListener("visibilitychange", () => (document.hidden ? stop() : play()));

  // The demo video plays muted while on screen (not under reduced motion; its controls stay).
  const video = $(".video video");
  if (video && !still.matches) {
    video.preload = "metadata";
    new IntersectionObserver(
      ([e]) => {
        if (e.isIntersecting) video.play().catch(() => {});
        else video.pause();
      },
      { threshold: 0.4 },
    ).observe(video);
  }
})();
