// Keeps a button where it is in the window while the text above it changes.

/// Once something in `section` is used, and until `button` is clicked, scroll
/// the page by as much as a change of the page moves `button`, when it is in
/// the window. A text that appears above a button while it is being pressed
/// would otherwise push it away from the pointer, and the click would be
/// lost. An observer runs as soon as the change is made, before the browser
/// handles the release of the mouse button.
export function keepInPlace(button: HTMLElement, section: HTMLElement): void {
  const placeInPage = () => button.getBoundingClientRect().top + window.scrollY;
  let keeping = false;
  let place = 0;
  let scrolled = 0;
  const look = () => {
    place = placeInPage();
    scrolled = window.scrollY;
  };
  section.addEventListener("focusin", () => {
    keeping = true;
    look();
  });
  // From the click on, the page is where the click's own code puts it.
  const stop = () => {
    keeping = false;
  };
  button.addEventListener("click", stop, { capture: true });
  window.addEventListener("scroll", look);
  window.addEventListener("resize", look);
  new MutationObserver(() => {
    const moved = placeInPage() - place;
    const top = place - scrolled;
    const inWindow = top < window.innerHeight && top + button.offsetHeight > 0;
    // Code that also scrolled has put the page where it wants it.
    if (keeping && moved !== 0 && inWindow && window.scrollY === scrolled)
      window.scrollBy(0, moved);
    look();
  }).observe(document.body, {
    attributes: true,
    characterData: true,
    childList: true,
    subtree: true,
  });
}
