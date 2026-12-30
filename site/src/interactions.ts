/**
 * The two behaviours the landing page needs, and nothing else.
 *
 * The theme is applied by an inline script in `<head>` before first paint;
 * everything here can wait for the module to load.
 */

const THEME_KEY = "theme";

function setupThemeToggle(): void {
  const toggle = document.getElementById("theme-toggle");
  if (!toggle) return;

  toggle.addEventListener("click", () => {
    const next = document.documentElement.dataset.theme === "dark" ? "light" : "dark";
    document.documentElement.dataset.theme = next;
    try {
      localStorage.setItem(THEME_KEY, next);
    } catch {
      // Storage can be unavailable (private mode, blocked cookies). The toggle
      // still works for this page view; it just will not be remembered.
    }
  });
}

function setupReveal(): void {
  const reveals = document.querySelectorAll<HTMLElement>(".reveal");
  if (reveals.length === 0) return;

  const showAll = (): void => {
    for (const node of reveals) node.classList.add("in");
  };

  try {
    if (!("IntersectionObserver" in window)) {
      showAll();
      return;
    }

    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) {
            entry.target.classList.add("in");
            observer.unobserve(entry.target);
          }
        }
      },
      { rootMargin: "0px 0px -10% 0px" },
    );

    for (const node of reveals) observer.observe(node);
  } catch {
    showAll();
  }
}

function setupMarquee(): void {
  const marquee = document.querySelector<HTMLElement>(".marquee");
  if (!marquee) return;

  try {
    if (!("IntersectionObserver" in window)) {
      marquee.classList.add("in-view");
      return;
    }

    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          marquee.classList.toggle("in-view", entry.isIntersecting);
        }
      },
      { rootMargin: "0px" },
    );

    observer.observe(marquee);
  } catch {
    marquee.classList.add("in-view");
  }
}

setupThemeToggle();
setupReveal();
setupMarquee();
