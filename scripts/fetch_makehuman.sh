#!/bin/sh
# Fetches the MakeHuman assets (CC0) that scripts/bake_makehuman.py bakes into www/fighter-body.bin:
# the base mesh, the default skeleton and its weights, and the macro targets for a young adult and
# an old one (gender, muscle and weight, the ethnic mix, height), from github.com/makehumancommunity/makehuman, into
# assets-src/makehuman/ (not committed: ~12 MB), with MakeHuman's teeth and tongue. Then: python3 scripts/bake_makehuman.py
set -eu
cd "$(dirname "$0")/.."
D=assets-src/makehuman
R=https://raw.githubusercontent.com/makehumancommunity/makehuman/master
mkdir -p "$D/targets"
get() { curl -sSf -A gitjourney-build -o "$2" "$R/$1"; }
get makehuman/data/3dobjs/base.obj "$D/base.obj"
get makehuman/data/rigs/default.mhskel "$D/default.mhskel"
get makehuman/data/rigs/default_weights.mhw "$D/default_weights.mhw"
for g in female male; do
  for a in young old; do
    for m in min average max; do
      for w in min average max; do
        f=universal-$g-$a-${m}muscle-${w}weight.target
        get "makehuman/data/targets/macrodetails/$f" "$D/targets/$f"
      done
    done
    for h in min max; do
      f=$g-$a-averagemuscle-averageweight-${h}height.target
      get "makehuman/data/targets/macrodetails/height/$f" "$D/targets/$f"
    done
    for e in african asian caucasian; do
      f=$e-$g-$a.target
      get "makehuman/data/targets/macrodetails/$f" "$D/targets/$f"
    done
  done
done
# the face's targets (nose, mouth, chin, eyes, ears, cheeks, brows, forehead, head shape), each
# fighter's own face mixed from them: the list from MakeHuman's modeling_modifiers.json
while read -r f; do
  mkdir -p "$D/targets/face/$(dirname "$f")"
  get "makehuman/data/targets/$f.target" "$D/targets/face/$f.target"
done < scripts/makehuman_face_targets.txt
get LICENSE.md "$D/LICENSE.md"
# MakeHuman's own teeth and tongue (CC0), from its system assets pack: just their files, read out of
# the 281 MB zip by range requests (their textures are read only by the bake, for the vertices'
# colours; nothing of them is shipped but those)
python3 -I scripts/fetch_zip_entries.py \
  https://files2.makehumancommunity.org/asset_packs/makehuman_system_assets/makehuman_system_assets_cc0.zip \
  "$D/system" teeth/teeth_base/ tongue/tongue01/
# CC0 martial-arts / tunic + loose trousers from MakeHuman Community asset packs (suits02 & pants01)
python3 -I scripts/fetch_zip_entries.py \
  https://files2.makehumancommunity.org/asset_packs/suits02/suits02_cc0.zip \
  "$D/cc0" clothes/rehmanpolanski_viking_tunic/
python3 -I scripts/fetch_zip_entries.py \
  https://files2.makehumancommunity.org/asset_packs/pants01/pants01_cc0.zip \
  "$D/cc0" clothes/toigo_wool_pants/
echo "fetched into $D: $(ls "$D/targets" | wc -l | tr -d ' ') targets"
