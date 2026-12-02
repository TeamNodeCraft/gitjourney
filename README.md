<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="www/brand/gitjourney-dark.svg">
    <img src="www/brand/gitjourney.svg" alt="gitJourney" width="420">
  </picture>
</h1>

<p align="center"><a href="https://gitjourney.com/"><b>Open gitJourney →</b></a></p>

A GitHub project's story, in the browser: enter a public repository and see its timeline,
leaderboard and day-to-day rhythm, and watch its history grow in a GPU-drawn playback. The
processing is Rust compiled to WebAssembly and runs in the visitor's tab. The site is static
(GitHub Pages).

## What it shows

- **History playback** (top): an animation of the whole history (default branch), inspired by
  Gource: directories as a tree, files as dots coloured by extension, and contributors beaming to
  the files they touch. Simulated in `core/src/journeyview.rs` (plain Rust, tested) and drawn by
  `viz/` with wgpu on WebGPU, or WebGL2 where the browser has no WebGPU. Each frame is one
  instanced draw: thousands of files cost under a millisecond. The renderer (about 600 KB
  gzipped) loads only when someone opens the playback.
  - **Views:** 2D; 3D (the tree grows in depth; drag to turn, pinch to zoom); 4D (the 2D tree with
    its recent past trailing into the distance, by feedback rendering on the GPU).
  - **Timeline:** scrub anywhere; a range bar zooms the strip; play at the end replays from the
    start. **Live** follows the repository in real time, new commits playing in as they arrive.
  - **Commit log:** each commit (author, message, date and time) as the playhead passes it, in a
    resizable panel; scrolling it rewinds the playback.
  - **Record:** a video (MP4 or WebM) of the picture with the date, names and commit log as shown,
    the gitJourney logo in the corner.
  - **A local repository** (desktop): **Open**, next to Track, or a folder dropped on the page.
    `www/localgit.js` reads its `.git` in the browser (HEAD and its branch, then the commit and
    tree objects, loose or packed, deltas resolved, inflated by the browser's own
    DecompressionStream) and works out each commit's files against its first parent, only where
    their trees differ. Nothing is uploaded and nothing is asked of GitHub; only git's own data
    is read, never the project's files, so private repositories and history-only clones work
    too (a shallow clone's cut commits count as roots, as in git). Checked against `git log
    --no-merges --no-renames --name-status`: relax 5,188 commits identical, read in 4.3 s;
    solidcraft 16,441 in 16 s; a full clone and a shallow one identical too. The overview comes
    from the history too, in the shapes GitHub's stats have: commits per author per week (the
    timeline, the leaderboard, the summary), the last year by day, weekday × hour in each
    author's own time zone (git keeps it), the tags as releases, and a period's commits.
    Lines added and removed, and languages, would need the files, so they don't show; stars,
    forks and issues are GitHub's. Checked on sharkdp/pastel: 541 commits, 51 authors, the top
    three and the busiest week as `git shortlog` and `git log` give them, and its 15 tags. It shows as `file://name` in
    the address box and the page's address (a page only ever learns a folder's name, not its
    path); Chrome and Edge keep the folders opened, so `file://name` (typed, or a bookmark)
    opens one again, the browser asking for permission when it must. Elsewhere it opens the
    picker.
- **gitFighter**: finds the fights in the history and replays them, early-arcade style. A fight is
  two authors changing or deleting files the other touched last, back and forth: each side
  landing 2 blows at least (one reply and over isn't a fight), no pause over 3 weeks (lockfiles don't count). The list shows
  each fight's two authors, exchanges, hits each way, dates and the files fought over; filter it by
  player, opponent or file, and sort it (most exchanges, closest, latest, earliest, longest).
  The list has two tabs: **Pair fights**, and the **Arena**: battles of three or more contributors
  overwriting each other's work (over the same files, or with each other within the week), at
  least 6 exchanges, each of three or more both hitting and being hit. The four most involved
  fight it out as a battle royal in a wrestling ring (a raised canvas, padded turnbuckles, red,
  white and blue ropes, the crowd in tiers round it rising when it's loud, camera flashes, a
  lighting rig, the big screen over the entrance): each commit is a blow at whoever's files it
  overwrote most, those two meeting in the middle while the others wait at the ropes, walking in
  when it's their turn; a wipe-out eliminates (`git branch -D`, announced so), and the last one
  standing wins (else the most files held, then points). The HUD's bars follow the two at it, a
  roster under them shows everyone (struck through once out), the stats card has a column each,
  and the announcer opens with `git merge -s octopus`. A battle that plays on by itself is
  followed by another battle; the arena is always the ring.
  A replay plays just that stretch, with who owns what and the leaderboard as they stood when it
  began; ordinary commits in it neither score nor charge, so the exchanges decide it (wipe-outs,
  then files held, then points). In a scene (chosen in the fight list, or random; a fight that
  plays on by itself gets a new one at random), each with its own ambience and music: Server
  room, Basement, Coffee shop, Bedroom, Gaming PC or Rooftop (a sunny "San Francisco" behind a
  parapet, a backdrop a little too flat to be true). Every contributor has a fighter of their own, the same each time, all from
  their name: height and build; an outfit (a gi with or without sleeves, a tank top and cargo
  trousers, a hoodie and jeans, boxer's trunks, a tracksuit) in its colours, with bare feet,
  trainers or boots to match; skin; hair colour and style (spiky, short, ponytail, bald, mohawk,
  afro, long, buzz cut, bun); facial hair; glasses; boxing gloves, hand wraps, fingerless gloves or
  bare fists, and a headband, bandana or cap, in their side's colour; an AI or a bot (Claude, ChatGPT, Copilot, Codex, dependabot, renovate, anything
  "[bot]"…, and a generic account rather than a person: "Admin", "root", "Your Name", "ubuntu",
  "jenkins"…) fights as a humanoid robot (shells in two paints over metal actuators, and one of
  four heads: a helmet with a visor, one big eye, a box with two eyes, a glass dome), marked 🤖; one near the top of the history's leaderboard (top 3, or a tenth of the
  commits) is an elite chrome battle endoskeleton with red eyes, marked 🦾 (built like a human
  skeleton in alloy: femurs, tibias and fibulas, a ribcage of curved ribs, vertebrae, clavicles and
  shoulder blades, a radius and ulna, a hinged jaw; hydraulics where the muscles would be); an "Agent …" wears a
  black suit and sunglasses (🕶️). A human's skin is [MakeHuman](http://www.makehumancommunity.org/)'s body
  (`core/src/fighter_mh.rs`; its assets are CC0): baked once (`scripts/fetch_makehuman.sh`, then
  `scripts/bake_makehuman.py`) into `www/fighter-body.bin` (3.1 MB, 1.9 MB gzipped; fetched when
  gitFighter opens): its mesh, its teeth and tongue (MakeHuman's own, fitted to each body as
  MakeHuman fits its proxies, their colours taken from their textures), the karate gi's belted
  tunic and loose trousers (MakeHuman Community's CC0 "Viking tunic" by rehmanpolanski and "wool
  pants" by toigo, fitted the same way; the tunic's cloth smoothed off the body), its
  skeleton's weights folded onto the fighter rig's 13 bones, and its macro targets, each on its
  own. Each body is made at run time from MakeHuman's macro sliders, mixed as MakeHuman's own
  modifiers mix its targets (`BodyShape`): age (25, its young adult, to 90), gender, muscle,
  weight, height and the ethnic mix. Everyone's gender slider is the same, male (no one's
  gender is guessed from their name); their own age (25 to 60), muscle (well above average, as a
  fighter's), weight (from their bulk) and height come from their name like the rest of their
  look, and the page can set anyone's body (`Arena.set_body_shape`). Then it's fitted onto the rig
  the poses, the IK, the knockdowns and the rigid parts are made for: each limb rotated onto the
  rig's and stretched to its length, the hips placed on its hips, the chest widened to its broad
  shoulders, the head placed by its eyes; so it comes out in the rig's bind pose, ready to skin. The clothes and hair go over it as below (the hair fitted to
  its skull); skin under a garment isn't drawn, decided on the procedural body the garment was
  shaped round, so a fuller body never shows through its clothes; its ambient occlusion comes from
  the points of everything round it. Until the file is here, or without it, the body is the
  procedural one: one skinned mesh, made for their look
  (`core/src/fighter_body.rs`): in sections (the torso, each arm, each leg, the head), each a set
  of shapes on the skeleton's bones (tapered limbs; the muscles as they lie: quads with the
  teardrop over the knee, hamstrings, two calf heads, the shin and Achilles, glutes, obliques,
  ribcage, lats, pecs, abs, trapezius, collarbones, deltoids, biceps, triceps, forearms; the
  skull, jaw, nose, lips, ears, hair, beards) blended by their signed distances and meshed (surface nets, the head finer); the
  sections overlap at the shoulders and hips rather than webbing. Skin-tight clothes (jeans, a
  tank top) are painted on the skin, its fabric and colour, not a surface of their own. Loose
  ones are garments over the bare body (trousers, shorts and their waistband, tops, sleeves),
  each a little larger, hemmed straight across like real cloth, and cut where the skin shows (a neckline, the gi's V, a tank top's armholes); the body
  under a garment isn't drawn at all, so nothing cuts through at a bend. Each fabric is shaded as
  itself, its pattern laid on the cloth (it moves with it) and faded where it'd be finer than a
  pixel: cotton canvas for a gi, denim (twill, flecks, worn fading) for jeans, knit ribs for a
  tank top or a hoodie, cotton twill for cargo trousers, satin's sheen for trunks and tracksuits,
  wool herringbone for a suit; all with folds and creases. Every
  vertex, body and garment, is weighted to its nearest bones and the GPU deforms it from the same
  skeleton the poses and the IK drive, so the clothes bend with it. Hair has its own shading
  (strands along its fall, a sheen across them); short styles are just that, on the head; long
  hair and ponytails are simulated, as are a gi's skirt below the belt, a suit's tails, belt and
  headband tails and a hoodie's strings (`core/src/fighter_cloth.rs`: Verlet chains and sheets
  under gravity, held to the bones, keeping their shape near the roots, not passing into the
  head, torso, thighs or arms). Hard things stay rigid on their bones: shoes (on an ankle joint that
  keeps them flat on the floor), gloves, belts, glasses, headwear; robots altogether. A robot's
  joints are driven by hydraulic pistons pinned at both ends (hip, knee, ankle, shoulder, elbow):
  a barrel on one, a chromed rod sliding out of it to the other, so each one strokes in and out
  as its joint bends. Skin and
  metal have their own shading (light under the skin; chrome's reflections). Everything is lit
  physically (GGX, Smith, Schlick: each surface's roughness and metalness; the ambient from the
  room's sky and ground, its reflections blurred by the roughness, the lamps in them), with
  procedural material maps: roughness, bumps and cavities for each floor (varnished boards,
  steel tiles, concrete with wet stains, carpet), wall (recessed mortar, panels' bevels), fabric
  (its weave and creases), skin (pores) and metal (brushed). Ambient occlusion: baked into each
  body's vertices from its distance field (armpits, under the chin, between the legs), the
  fighters' bodies as spheres darkening the floor and walls near them, and the cavities of the
  materials; it shuts out reflections as well (specular occlusion). Bodies keep an athlete's
  proportions: shoulders about a quarter of the height across, the pelvis as wide as the ribs.
  They move like fighters: feet planted by inverse kinematics (a two-bone solve per leg; the
  hips drop where a foot couldn't reach), a walking gait where they move (each foot planted 60%
  of the cycle, the body rising over it and dipping when both are down), bobbing and weaving and
  shuffling between blows, and a blocked blow often ducked under (or a sweep jumped over). Each of their commits is a move: changing or deleting files the other
  touched last is an attack (a punch, a kick from 3 files, a blast from 8, a sweep when it is
  mostly deletions), scoring more for whoever is higher on the leaderboard at that moment; a file
  its owner touched in the last 3 days is an edit war (the blow is blocked, ducked or jumped, but
  the file still changes hands). **Health is code**: each fighter's stake is the files they've
  committed to in the fight, and any of theirs the other changed; their health is how many of
  those they're still the last to have touched, against the most they've held this round (the
  HUD shows it beside their commits, as files held). A blow costs exactly the files it took. A
  **K.O. is a wipe-out**: a commit that leaves the other last-touching none of their files (with
  at least 3 held that round; with fewer at stake, losing them all leaves a sliver). Taking back
  files nobody holds (deleted ones, new ones) heals. Other commits charge the super meter (10 commits),
  and a full meter makes the next commit a super. Git itself has moves: **git rebase** (a commit
  older than the one before it in history's order (a day, in a patch; an hour, against its
  parent locally) was placed there later, rebased or cherry-picked: it dashes in out of the past,
  unblockable), **git push --force** (20+ of the other's files at once, 10+ deleted, or "force push"
  in the message: an energy orb forms between the palms, crackling, and flies; it bursts with
  a white flash, time held, the camera punching in and shaking, shockwave rings across the
  floor, a pillar of light, debris and sparks), **git revert** (reverting the other's commit, by
  its subject; reverting your own is an **undo**), **hotfix** (hotfix, urgent, critical,
  security), **oops** ("fix typo", "oops", "fixup!", "forgot…": a stumble), whose health moves
  only with the files they hold, and **combos** (overwrites with no reply between, within 30
  minutes). Points come from commits and hits; a wipe-out wins a round, and the history's end
  decides on wipe-outs, then files held, then points. A knockdown is physics: the
  body tips back over its heels under gravity, the knees giving way, lands on its back, bounces
  and settles, the feet sliding back under friction, the arms, legs and head lagging behind and
  flopping on impact (damped springs); integrated from the blow each time, so scrubbing to any
  moment shows the same fall. The elite endoskeleton's knee is a hinge: a fork on the femur
  round a lug on the tibia, an axle and its bolts through them, a kneecap riding the bend, the
  knee's and calf's pistons behind the leg on brackets. The final bell is a scene of its own: the loser goes down (or stays
  down), a winner who was down gets up; the room dims and a spotlight comes up on them, the
  camera swings round low to their front, confetti comes down, and they celebrate their own way (each character has theirs, from
  their name, like their look: a fist pump, a jumping V, a biceps flex, a bow, pointing to the
  sky, a dance, arms crossed, high kicks, raising the roof or shadowboxing, at their own tempo,
  leading with their own arm);
  then the fight's stats come up beside them, row by row, counting up, the better of each in
  gold, just the ones that tell the fight, all from git: wipe-outs, files held at the end (of
  their stake), commits, overwrites, the fastest reply (how soon after the other touched a file
  they overwrote it), and force pushes when there were any. It's sized to the stage, clear of
  the controls. Then, Netflix style, the next fight counts down (10 seconds; Play now or Enter,
  Cancel or Escape; N skips to it any time): the fights the picker's filters let through come
  first, in its order (a player, an opponent, a file), then one not yet watched, drawn at random
  but favouring long, close fights; once all have been seen, a rematch. Watched fights are
  remembered in this browser, per repository. Each move's caption starts with its commit's short hash: for a
  GitHub history it links to the commit there (in a new tab, pausing the fight); for a local
  folder it's just the hash. Rust throughout:
  `core/src/fighter.rs` holds the rules (plain functions of the history, tested; the same
  history gives the same fight, so the scrubber jumps anywhere), the fight's playback and each
  frame's scene (the fighters' poses, the rooms, the effects), and `viz/src/arena.rs` draws it
  with wgpu: lit, patterned and tone-mapped, a polished floor showing the fighters'
  reflections, 4× multisampled. `www/fighter.js` feeds it the shared history (www/history.js) and draws the
  HUD. Sound (`www/fighter-audio.js`, the Web Audio API, all synthesised, no files): fight sounds
  timed to the blows (whooshes, punches, kicks, blasts, blocks, a clang when a robot is hit, the
  K.O., the bell, a fanfare) and an announcer through the browser's speech, calling it in git's language (each round a `git checkout -b round-N`, then "Merge conflict!"; a wipe-out, or "Working tree clean" when the winner lost nothing; `git push --force`, `git rebase`, `git revert`, `git revert HEAD`, a squash, a hotfix, a `fixup!`, overwrites in a row; "Merged into main" for the winner), the banner showing the same words (one table, `www/fighter-calls.js`); each room's own
  ambience, quiet under the fight (the server room's air conditioning, hard drives and UPS beep;
  the basement's echoing drips, furnace and pipes; the café's grinder, steam wand, till and door
  bell; a clock, crickets and a passing car at 3 a.m.; the gaming rig's fans, coil whine, clicky
  keys and chat pings; a breeze, gulls and a far foghorn on the rooftop over the bay); and music made from a chord progression in a
  style for each room (techno, dark, lo-fi, synthwave, an arcade theme). Sound and Music switch off
  separately; nothing plays before a click. Everything is in the arena: a "choose your fighters"
  card over it before the fight, then a bar along its bottom (play, the scrubber, new fight,
  room, sound, music, full screen, which falls back to filling the window where the browser won't
  go full screen; in it the bar hides while the mouse rests). Keys: Space plays or pauses, ← → step
  through the moves, F goes full screen, Esc leaves it. `cargo run --release -p gitjourney-core --example fight < log` replays a `git log` (see
  `core/examples/fight.rs`) through the rules.
- **Project timeline:** commits per day (7-day average) wherever GitHub's daily data covers the
  view (the last 12 months), else per week (4-week average); lines added and removed, releases,
  and the top authors' weekly lanes. Drag across it to zoom, double-click to zoom out.
- **Leaderboard** by week, month or all time; click an author for their detail, or list a
  period's commits. **Export** it as a plain-text activity report (issues, triage, merges and
  commits, with top 10s), CSV, an image, or a retro arcade card.
- **Lines of code by language** (Rust, C, C++, headers, JS, Python, …) on the overview,
  estimated from GitHub's bytes per language (marked ≈). The timeline adds a **lines-of-code band**: the running
  total of lines added minus removed, week by week (from GitHub's stats, so its top authors).
- **Lines added and removed per commit**, on request (GitHub's own stats give lines by week for
  its top authors only, and none at all for repositories with 10,000+ commits): **Count with
  GitHub (GraphQL)** asks for each commit's additions/deletions, 100 commits a request, several
  date ranges at once. Fast; needs the visitor's token (about 1 request per 100 commits). The
  counts fill the churn bars and the lines-of-code band for all authors, and show in the
  playback strip's tooltips. They are kept in the browser for next time.
- **Last 12 months by day** (streaks) and **when commits happen** (weekday × hour).

## Where the data comes from

- **The GitHub API**, from the visitor's browser: 6 requests for the main view and panels.
  Without sign-in GitHub allows 60 requests an hour; a visitor can add their own token (under the
  address field) for 5,000. The token is checked with `/rate_limit`, sent only to
  api.github.com, and kept in the tab (or the device, if they tick Remember). Never put a token
  in the site itself: it is public. The page's Content-Security-Policy allows connections only to
  api.github.com.
- **The history** (the playback's and gitFighter's: downloaded once for both, and kept). The
  loader is Rust, `core/src/history.rs`: all of what follows, with no I/O of its own. Its I/O (GitHub
  through the tracker's counted requests, the device's copy, the clock) is `www/history.js`, which
  runs it in the page through `viz/src/history.rs`; so the loader, its splits and its brakes are
  tested natively against a simulated GitHub (merges, side branches each before the other, answers
  cut at the size, refusals, no answers, saved stretches that loop), without a request. The
  playback and gitFighter each listen to it, so either can start it and the other takes what's
  there; gitFighter doesn't need the playback's renderer.

  A browser can't clone from github.com (its git endpoint sends no
  CORS header, and codeload's archives allow only GitHub's own origin), but the API's compare
  can answer as `git format-patch`: every commit in the range with the files it touched. So:
  First it maps the history from the newest commit back: each boundary is the commit 300 down
  the previous boundary's own commit list (1 request), so it is that boundary's ancestor. A chunk
  is everything the newer boundary has that the older one hasn't, which in git terms is
  `older..newer`, and the compare of an ancestor gives exactly that: one patch, ~300 commits with
  all their files. The page reads the file headers and skips the code. Consecutive boundaries cut
  the history with nothing missed, even when it is merge-heavy or has several roots, where
  boundaries by date order alone would leave commits out.

  The map is walked first (one chunk downloading meanwhile at most), then the whole history
  downloads at once, 4 chunks at a time, the oldest first, and the chunk the picture waits on
  always at once. Patches are read as they stream in: each commit goes to the picture as soon as
  it is whole, oldest first, so a 70 MB chunk shows within seconds, not after a minute. A patch
  past 8 MB (binary files come in full: fonts, images) is cut and asked for again from its last
  whole commit, while that brings commits the stretch hasn't had (from a commit on a side branch,
  the other branches come again, and GitHub can put two side branches each before the other, so
  the stretch is split exactly instead), and a single commit bigger than that comes as GitHub's
  answer for that one commit, which lists binary files without them. A stretch reached two ways at
  once (a merge's) is asked for once: the second way waits for the first's answer to be saved. makepad/makepad
  on real GitHub: the map in 5 s, 496 commits on screen at 8 s (was the first one at 51 s). What came is kept on the
  device (IndexedDB): the map, and each range's commits (or how it split); a range ends at
  commits, so what it holds never changes, and a later visit asks for the newest page (1
  request) and only what is new. A chunk GitHub can't make in one patch (422) splits into exact parts, each a range from
  a commit to one with it in its history, so no part takes in older history again: a side
  branch becomes the range from where it forked; along the newer end's first-parent line, a few
  probes find how far it still holds the older end; a merge splits at the parent that does. A
  branch with no common ancestor (404) loads as a history of its own. Merges have no files of
  their own, as in git log.

  Brakes: each load has a budget of requests (about twice what its size should need), a part
  GitHub still can't make is skipped with a note rather than asked for again, splitting has
  limits, a few requests without an answer stop the load (the network), and a saved stretch that
  leads back into itself is passed over, not followed. A load stopped by the hour's requests
  carries on where it was on the next play. Requests for every commit (checked against each repository's own git history, GitHub
  simulated): makepad/relax (5,188 commits, one chunk GitHub can't make) 112;
  bevyengine/bevy (12,625) 89; tangency-labs/solidcraft (16,441, two roots and thousands of
  merges) 254. The download is the patches' code as well: ~4.7 MB per 300 of relax's commits.
- **The overview's answers** (the repository, its stats, releases, languages, a period's commits)
  are kept on the device for an hour too, so a reload or another tab asks GitHub nothing.

## Layout

```
core/     the processing, the playback simulation and gitFighter: plain Rust, no dependencies
web/      the tracker's wasm: extern "C" exports over core (no wasm-bindgen)
viz/      the playback's and gitFighter's renderers, and the history loader's bridge: wgpu + wasm-bindgen over core
voice/    gitFighter's announcer: Kokoro-82M written out in Rust (no ONNX runtime), its vocoder on the GPU (wgpu);
          text to phonemes with the CMU Pronouncing Dictionary (voice/data/, packed by scripts/pack_cmudict.py)
www/      the site: index.html, tracker.js, history.js, playback.js, fighter.js, brand/ (the wordmark, light and dark)
brand-source/   the traced wordmark; scripts/wordmark.py cleans its Journey into www/brand/ and
                sets git in Baloo 2 ExtraBold (OFL; pass the font with --font)
scripts/icon.py   cuts the cursive J out of the wordmark: the icon (www/brand/icon*.svg, icon-180.png)
scripts/fetch_makehuman.sh, scripts/bake_makehuman.py   MakeHuman's body (CC0) into www/fighter-body.bin
vendor/relax   relax, the developer JIT, as a git submodule (development only)
scripts/relax.sh   builds relax from the submodule once and runs it on a gitjourney-* package
.github/workflows/pages.yml   builds the site and publishes it to GitHub Pages
```

## Build and view

```sh
./build.sh   # cargo nightly + rust-src (-Z build-std for wasm32), then wasm-bindgen
./serve.sh   # http://localhost:8020
```

`build.sh` needs the wasm-bindgen CLI at the version `viz/Cargo.toml` pins:
`cargo install wasm-bindgen-cli --version 0.2.100 --locked`. The Pages workflow does the same on
every push to `main` (enable Pages with "GitHub Actions" as the source).

## Develop with relax

relax runs the native crates straight from source, patching edits into the running program. It
is a submodule (`git clone --recurse-submodules`, or `git submodule update --init`), built the
first time `scripts/relax.sh` runs:

```sh
scripts/relax.sh run gitjourney-core          # the harness (core/src/main.rs): timeline + playback timings
scripts/relax.sh test --live gitjourney-core  # tests re-run on save
```

`PASSES=100` keeps the harness running, so you can edit `core/src/*.rs` while it runs. The site
itself is built by cargo, not relax: relax is for the edit-run loop.

## Adding a function

1. Write it in `core/src/`, with tests, and iterate under relax.
2. Export it in `web/src/lib.rs` as `#[no_mangle] pub extern "C" fn`, taking numbers and pointers
   into linear memory (`alloc_u32` a buffer, copy in, call, read the result, `dealloc_u32`).
3. Call it from `www/tracker.js` through `wasm.<name>`.

## Licence

The source code is MIT licensed (`LICENSE`), © 2026 Alex Mitchell. The gitJourney name and logo
(`www/brand/`, `brand-source/`) are not covered by that licence. The wordmark's "git" is set in
Baloo 2 (SIL Open Font License). Whatever a visitor exports from the site is theirs to use; the
repositories it shows belong to their owners, under their own licences.

## Credit

The history playback is inspired by [Gource](https://gource.io/), Andrew Caudwell's visualisation of
a project's history. gitJourney's playback is its own code (Rust, wgpu), extending the idea with a
3D view, a 4D view (the past trailing into the distance), live following, a commit log and video
recording.

gitFighter's people are built on [MakeHuman](http://www.makehumancommunity.org/)'s base mesh,
skeleton, shape targets, teeth and tongue (by Manuel Bastioni and the MakeHuman team), released under CC0 1.0;
gitJourney uses its assets only, not its code.

gitFighter's announcer speaks with [Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M) by hexgrad
(Apache-2.0; its am_fenrir voice): gitJourney's own Rust implementation of its network runs the weights
of the int8 ONNX published at onnx-community/Kokoro-82M-v1.0-ONNX, fetched from Hugging Face in the
browser. Its words are found in the [CMU Pronouncing Dictionary](https://github.com/cmusphinx/cmudict)
(© Carnegie Mellon University, BSD-style licence: voice/data/CMUDICT-LICENSE).
