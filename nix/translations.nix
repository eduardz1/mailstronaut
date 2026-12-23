# One package for each direction that can be translated, such as `fr-en`, as files with fixed
# hashes. `nix/add-translation.sh` adds one. The application finds them in the data
# directories, and can fetch the same files itself when asked to in Settings.
{ pkgs }:
let
  inherit (pkgs) lib;
in
lib.mapAttrs (
  direction: entry:
  let
    file =
      name: hash:
      pkgs.fetchurl {
        url = "https://huggingface.co/Helsinki-NLP/${entry.model}/resolve/${entry.revision}/${name}";
        inherit hash;
      };
    folder = "share/mailstronaut/translation/${direction}";
  in
  (pkgs.linkFarm "mailstronaut-translation-${direction}" (
    lib.mapAttrs' (name: hash: lib.nameValuePair "${folder}/${name}" (file name hash)) entry.files
    // {
      "${folder}/model.json" = pkgs.writeText "model.json" (
        builtins.toJSON (
          {
            inherit (entry) model revision license;
            author = "Language Technology Research Group at the University of Helsinki";
          }
          // lib.optionalAttrs (entry ? target) { inherit (entry) target; }
        )
      );
    }
  )).overrideAttrs
    {
      meta = {
        description = "OPUS-MT model that translates ${direction} for Mailstronaut";
        homepage = "https://huggingface.co/Helsinki-NLP/${entry.model}";
        license =
          {
            "cc-by-4.0" = lib.licenses.cc-by-40;
            "apache-2.0" = lib.licenses.asl20;
          }
          .${entry.license};
      };
    }
) (lib.importJSON ../assets/translations.json)
