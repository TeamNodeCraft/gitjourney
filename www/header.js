// The top bar: once the hero's repo box has scrolled out of view, the bar slides down from the
// top with its own wordmark (left; it takes you back to the top) and repo box (centre), kept in
// step with the hero's box. (Sponsor and GitHub sit at the top right at all times: .corner.)

const $ = (s) => document.querySelector(s);
const bar = $('#topbar');

new IntersectionObserver(([e]) => {
  const show = !e.isIntersecting && e.boundingClientRect.top < 0;
  bar.classList.toggle('show', show);
  bar.inert = !show;
  if (show) $('#repo2').value = $('#repo').value;
}).observe($('#form'));

// The Support (and About: the logo) note: opens as a dialog (Esc, Close, or a click outside it closes it).
const support = $('#support');
$('#support-open')?.addEventListener('click', () => support?.showModal());
$('#logo-about')?.addEventListener('click', () => support?.showModal());
support?.addEventListener('click', (e) => { if (e.target === support) support.close(); });
$('#support-close')?.addEventListener('click', () => support?.close());
