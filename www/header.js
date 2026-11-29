// The header's scroll animation. As the page scrolls, the hero's wordmark flies (shrinking) into
// the top bar's left and its repo box into the bar's centre, landing as the hero box would reach
// the bar; the bar's background fades in meanwhile. Once they land, the bar's own wordmark and box
// take over (and the hero's hide); scrolling back up plays it in reverse. Scroll-linked, not
// timed: the position decides where everything is. With reduced motion, the bar just appears.

const $ = (s) => document.querySelector(s);
const hero = { logo: $('.hero h1 img'), form: $('#form'), fade: [$('.hero .examples'), $('.hero .token-line')] };
const bar = { el: $('#topbar'), logo: $('#topbar-logo img'), form: $('#form2') };
const still = matchMedia('(prefers-reduced-motion: reduce)');

let nat = null; // the hero's wordmark and box where the page puts them (page coordinates)
let tgt = null; // their places in the bar (viewport coordinates: the bar is fixed)
let raf = 0;

const pageRect = (el) => {
  const b = el.getBoundingClientRect();
  return { x: b.left + scrollX, y: b.top + scrollY, w: b.width, h: b.height };
};
const viewRect = (el) => {
  const b = el.getBoundingClientRect();
  return { x: b.left, y: b.top, w: b.width, h: b.height };
};

function measure() {
  hero.logo.style.transform = hero.form.style.transform = '';
  nat = { logo: pageRect(hero.logo), form: pageRect(hero.form) };
  tgt = { logo: viewRect(bar.logo), form: viewRect(bar.form) };
  update();
}

/** Puts `el` a fraction `p` of the way from where it starts on screen (`n`, at the top of the
 * page) to `t` in the bar, scaled to fit it; the page scrolling under it doesn't carry it off.
 * `centre`: lines up the centres (the box), else the left edges (the wordmark). */
function fly(el, n, t, p, centre) {
  // (where the page has it now, which the transform corrects from)
  const nowX = n.x - scrollX, nowY = n.y - scrollY;
  const e = p * p * (3 - 2 * p); // (eased)
  const s = 1 + (t.h / n.h - 1) * e;
  const y = n.y + (t.y - n.y) * e;
  const x = centre ? n.x + n.w / 2 + (t.x + t.w / 2 - (n.x + n.w / 2)) * e - (n.w * s) / 2 : n.x + (t.x - n.x) * e;
  el.style.transformOrigin = '0 0';
  el.style.transform = `translate(${x - nowX}px, ${y - nowY}px) scale(${s})`;
}

function update() {
  raf = 0;
  if (!nat) return;
  // the flight: over the first ~200 px of scrolling (or the hero box's way to the bar, if longer)
  const dist = Math.max(200, nat.form.y - tgt.form.y);
  const p = Math.min(Math.max(scrollY / dist, 0), 1);
  const landed = p >= 1;
  bar.el.style.setProperty('--p', String(Math.min(1, p * 1.25)));
  bar.el.classList.toggle('show', landed);
  bar.el.inert = !landed;
  if (landed) bar.form.querySelector('input').value = hero.form.querySelector('input').value;
  for (const el of hero.fade) if (el) el.style.opacity = String(Math.max(0, 1 - p * 2.5));
  if (still.matches || landed || p === 0) {
    hero.logo.style.transform = hero.form.style.transform = '';
    hero.logo.style.visibility = hero.form.style.visibility = landed ? 'hidden' : '';
    return;
  }
  hero.logo.style.visibility = hero.form.style.visibility = '';
  fly(hero.logo, nat.logo, tgt.logo, p, false);
  fly(hero.form, nat.form, tgt.form, p, true);
}

addEventListener('scroll', () => { if (!raf) raf = requestAnimationFrame(update); }, { passive: true });
addEventListener('resize', () => requestAnimationFrame(measure));
addEventListener('load', measure);
// (the hero's layout changes when a repository loads: the wordmark gets smaller)
new MutationObserver(() => requestAnimationFrame(measure)).observe(document.body, { attributes: true, attributeFilter: ['class'] });
new ResizeObserver(() => requestAnimationFrame(measure)).observe($('.hero'));
measure();
