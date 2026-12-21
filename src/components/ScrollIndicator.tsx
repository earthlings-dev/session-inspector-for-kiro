/** Native overlay thumbs disappear on some desktops. Keep a draggable indicator in sync with the native viewport. */
import { onSettled } from "solid-js";

/** Place directly inside a vertical scroller. Layout changes and live inserts both affect its thumb. */
export function ScrollIndicator() {
  let thumb!: HTMLDivElement,
    scale = 1,
    start = 0,
    top = 0;
  onSettled(() => {
    const area = thumb.parentElement!;
    let frame = 0;
    function update() {
      frame = 0;
      const r = area.getBoundingClientRect();
      const h = area.clientHeight;
      const remaining = area.scrollHeight - h;
      const native =
        area.offsetWidth -
        area.clientWidth -
        parseFloat(getComputedStyle(area).borderRightWidth) -
        parseFloat(getComputedStyle(area).borderLeftWidth);
      thumb.hidden = remaining < 2 || native > 2 || h < 36;
      if (thumb.hidden) return;
      const length = Math.max(26, (h * h) / area.scrollHeight);
      scale = remaining / (h - length);
      Object.assign(thumb.style, {
        height: length + "px",
        left: r.right - 12 + "px",
        top: r.top + area.scrollTop / scale + "px",
      });
    }
    function schedule() {
      if (!frame) frame = requestAnimationFrame(update);
    }
    const resize = new ResizeObserver(schedule);
    function observe() {
      resize.disconnect();
      resize.observe(area);
      for (const node of area.children) if (node !== thumb) resize.observe(node);
      schedule();
    }
    const mutation = new MutationObserver(observe);
    mutation.observe(area, { childList: true });
    observe();
    area.addEventListener("scroll", schedule);
    window.addEventListener("resize", schedule);
    return () => {
      cancelAnimationFrame(frame);
      resize.disconnect();
      mutation.disconnect();
      area.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", schedule);
    };
  });
  return (
    <div
      ref={(el) => {
        thumb = el;
      }}
      class="scrollThumb"
      aria-hidden="true"
      hidden
      onPointerDown={(e) => {
        thumb.setPointerCapture(e.pointerId);
        start = e.clientY;
        top = thumb.parentElement!.scrollTop;
        e.preventDefault();
      }}
      onPointerMove={(e) => {
        if (thumb.hasPointerCapture(e.pointerId))
          thumb.parentElement!.scrollTop = top + (e.clientY - start) * scale;
      }}
    />
  );
}
