// The header's scroll animation. As the page scrolls, the hero's wordmark flies (shrinking) into
// the top bar's left and its repo box into the bar's centre; the bar's background fades in.
//
// Seamless by construction:
// - The wordmark and box you see in the bar are the same elements that flew there: nothing is
//   swapped at the landing (the bar's own copies only mark where to land).
// - They are position: fixed the whole way, placed purely from the scroll progress, so the page
//   scrolling under them never carries them (a transform corrected after the scroll would trail
//   it by a frame and jitter). Their places in the page keep their size, so nothing reflows.
// With reduced motion they stay put, and the bar's own copies simply appear once scrolled past.

const $ = (s) => document.querySelector(s);
const hero = { logo: $('.hero h1 img'), logoSlot: $('.hero h1'), form: $('#form'), formSlot: $('#form-slot'), fade: [$('.hero .examples'), $('.hero .token-line')] };
const bar = { el: $('#topbar'), logo: $('#topbar-logo img'), form: $('#form2') };
const still = matchMedia('(prefers-reduced-motion: reduce)');

let nat = null; // the wordmark and box where the page puts them, at the top of the page
let tgt = null; // their places in the bar (on screen: the bar is fixed)
let raf = 0;

const els = [hero.logo, hero.form];

/** The elements back in the page's flow (to measure, or with reduced motion). */
function unfix() {
  for (const el of els) {
    el.style.position = el.style.left = el.style.top = el.style.width = el.style.transform = el.style.zIndex = '';
  }
  hero.logoSlot.style.height = hero.formSlot.style.height = '';
}

function measure() {
  unfix();
  const page = (el) => {
    const b = el.getBoundingClientRect();
    return { x: b.left + scrollX, y: b.top + scrollY, w: b.width, h: b.height };
  };
  const view = (el) => {
    const b = el.getBoundingClientRect();
    return { x: b.left, y: b.top, w: b.width, h: b.height };
  };
  nat = { logo: page(hero.logo), form: page(hero.form) };
  tgt = { logo: view(bar.logo), form: view(bar.form) };
  update();
}

/** `el` fixed a fraction `p` (eased) of the way from its place at the top of the page (`n`) to
 * `t` in the bar, scaled to its height. `centre`: lines up the centres (the box), else the left
 * edges (the wordmark). */
function place(el, n, t, p, centre) {
  const e = p * p * (3 - 2 * p);
  const s = 1 + (t.h / n.h - 1) * e;
  const y = n.y + (t.y - n.y) * e;
  const x = centre ? n.x + n.w / 2 + (t.x + t.w / 2 - (n.x + n.w / 2)) * e - (n.w * s) / 2 : n.x + (t.x - n.x) * e;
  el.style.position = 'fixed';
  el.style.left = `${n.x}px`;
  el.style.top = `${n.y}px`;
  el.style.width = `${n.w}px`;
  el.style.zIndex = '55';
  el.style.transformOrigin = '0 0';
  el.style.transform = `translate(${x - n.x}px, ${y - n.y}px) scale(${s})`;
}

function update() {
  raf = 0;
  if (!nat) return;
  // the flight: over the first ~200 px of scrolling (or the box's own way to the bar, if longer)
  const dist = Math.max(200, nat.form.y - tgt.form.y);
  const p = Math.min(Math.max(scrollY / dist, 0), 1);
  bar.el.style.setProperty('--p', String(Math.min(1, p * 1.25)));
  for (const el of hero.fade) if (el) el.style.opacity = String(Math.max(0, 1 - p * 2.5));
  hero.logo.classList.toggle('to-top', p >= 1);

  if (still.matches) {
    // no flight: the bar's own copies appear once the hero box has scrolled past
    unfix();
    const past = scrollY >= nat.form.y - tgt.form.y;
    bar.el.classList.toggle('show', past);
    bar.el.inert = !past;
    if (past) bar.form.querySelector('input').value = hero.form.querySelector('input').value;
    return;
  }
  bar.el.classList.remove('show');
  bar.el.inert = true;
  // (their places in the page keep their size while they are fixed)
  hero.logoSlot.style.height = `${nat.logo.h}px`;
  hero.formSlot.style.height = `${nat.form.h}px`;
  place(hero.logo, nat.logo, tgt.logo, p, false);
  place(hero.form, nat.form, tgt.form, p, true);
}

// the wordmark in the bar takes you back to the top
hero.logo.addEventListener('click', () => {
  if (hero.logo.classList.contains('to-top')) scrollTo({ top: 0, behavior: still.matches ? 'auto' : 'smooth' });
});

addEventListener('scroll', () => { if (!raf) raf = requestAnimationFrame(update); }, { passive: true });
addEventListener('resize', () => requestAnimationFrame(measure));
addEventListener('load', measure);
still.addEventListener('change', measure);
// (the hero's layout changes when a repository loads: the wordmark gets smaller)
new MutationObserver(() => requestAnimationFrame(measure)).observe(document.body, { attributes: true, attributeFilter: ['class'] });
measure();
