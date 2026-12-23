#!/usr/bin/env bash
# Pin a translation model, for example:
#   nix/add-translation.sh fr-en opus-mt-tc-big-fr-en
#   nix/add-translation.sh en-pt opus-mt-tc-big-en-pt '>>por<<'
# The third word is what a model that writes several languages needs to hear first.
# It writes assets/translations.json, which the packages, the Home Manager option and the
# Settings of the application read.
set -euo pipefail
direction=${1:?languages, such as fr-en} model=${2:?a model of Helsinki-NLP} target=${3:-}
catalogue="$(dirname "${BASH_SOURCE[0]}")/../assets/translations.json"
[[ -s $catalogue ]] || echo '{}' > "$catalogue"
site=https://huggingface.co
about=$(curl -sfL "$site/api/models/Helsinki-NLP/$model?blobs=true")
revision=$(jq -r .sha <<< "$about")
weights=pytorch_model.bin
if jq -e '.siblings[] | select(.rfilename == "model.safetensors")' <<< "$about" > /dev/null; then
  weights=model.safetensors
fi
files='{}'
bytes=0
for name in config.json source.spm vocab.json "$weights"; do
  url="$site/Helsinki-NLP/$model/resolve/$revision/$name"
  # Large files already have their hash in the listing; small ones are fetched for it.
  hash=$(jq -r --arg name "$name" '.siblings[] | select(.rfilename == $name) | .lfs.sha256 // empty' <<< "$about")
  [[ -n $hash ]] || hash=$(curl -sfL "$url" | sha256sum | cut -d' ' -f1)
  size=$(jq -r --arg name "$name" '.siblings[] | select(.rfilename == $name) | .size' <<< "$about")
  bytes=$((bytes + size))
  hash=$(nix hash convert --hash-algo sha256 --to sri "$hash")
  files=$(jq --arg name "$name" --arg hash "$hash" '.[$name] = $hash' <<< "$files")
done
jq -S --arg direction "$direction" --arg model "$model" --arg revision "$revision" \
  --arg license "$(jq -r .cardData.license <<< "$about")" --arg target "$target" --argjson files "$files" --argjson bytes "$bytes" \
  '.[$direction] = ({model: $model, revision: $revision, license: $license, files: $files, bytes: $bytes}
    + if $target == "" then {} else {target: $target} end)' "$catalogue" > "$catalogue.new"
mv "$catalogue.new" "$catalogue"
echo "$direction: $model at ${revision:0:8}"
