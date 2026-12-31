# Optional Home Manager integration. It writes native Nix files: `settings` and `keymap` are the
# same data the application reads, so no option mirrors a Rust field and no other
# configuration format exists. docs/CONFIGURATION.md describes the ownership contract.
self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.mailstronaut;
  configPath = "${config.xdg.configHome}/mailstronaut/config.nix";
  systemdConfigPath = lib.replaceStrings [ "%" "$" ] [ "%%" "$$" ] (
    lib.escape [ "\\" "\"" ] configPath
  );
  managedHeader = "# Managed by programs.mailstronaut\n";
  native =
    managed:
    pkgs.writeText "mailstronaut-config.nix" (
      lib.optionalString managed managedHeader
      # In several lines it would also break strings into indented ones, which do not keep every
      # signature as it was.
      + lib.generators.toPretty { multiline = false; } (
        {
          schemaVersion = 1;
        }
        // cfg.settings
        // lib.optionalAttrs managed { managed = true; }
      )
    );
in
{
  options.programs.mailstronaut = {
    enable = lib.mkEnableOption "the Mailstronaut email client";
    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "inputs.mailstronaut.packages.\${system}.default";
      description = "The Mailstronaut package to install.";
    };
    settings = lib.mkOption {
      type = lib.types.attrsOf lib.types.anything;
      default = { };
      example = lib.literalExpression ''
        {
          appearance = "dark";
          accounts = [ {
            id = "personal";
            provider = "icloud";
            address = "person@icloud.com";
            displayName = "iCloud";
            userName = "person";
            auth = { kind = "password"; secretRef = "personal-icloud"; };
          } ];
        }
      '';
      description = ''
        Native Mailstronaut configuration, exactly as config.nix would contain it.
        Passwords and tokens never belong here: `secretRef` names a keyring entry.
      '';
    };
    mutableSettings = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Keep one writable config.nix owned by the application instead of a read-only
        managed link. Declared attributes are reapplied on every activation and
        undeclared values survive; whole lists replace. Removing a declaration stops
        enforcing it without changing the current value.
      '';
    };
    keymap = lib.mkOption {
      type = lib.types.nullOr (lib.types.attrsOf lib.types.anything);
      default = null;
      example = lib.literalExpression ''
        {
          mode = "helix";
          bindings = [
            { keys."ctrl-j" = "mailstronaut::NextConversation"; }
          ];
        }
      '';
      description = ''
        Keyboard shortcuts, exactly as keymap.nix would contain them. Settings then shows them and
        does not change them. Without this, keymap.nix belongs to Settings and to you.
      '';
    };
    themes = lib.mkOption {
      type = lib.types.attrsOf (lib.types.either lib.types.path (lib.types.attrsOf lib.types.anything));
      default = { };
      example = lib.literalExpression ''
        {
          mine = { accent = "#8ba4b0"; unread = "#e46876"; };
          another = ./another.nix;
        }
      '';
      description = ''
        Themes of your own, as a theme file would contain them. `settings.theme.dark = "mine"`
        and `settings.theme.light` choose one.
      '';
    };
    dictionaries = lib.mkOption {
      type = lib.types.listOf lib.types.package;
      default = [ ];
      example = lib.literalExpression "with pkgs.hunspellDicts; [ en_GB-ise fr-moderne it_IT ]";
      description = ''
        Hunspell dictionaries that check the spelling of what you write. Any dictionary already
        installed for other programs is found as well; `settings.spelling.dictionaries` narrows
        the choice by name.
      '';
    };
    translations = lib.mkOption {
      type = lib.types.listOf (
        lib.types.enum (lib.attrNames (lib.importJSON ../assets/translations.json))
      );
      default = [ ];
      example = [
        "fr-en"
        "en-fr"
      ];
      description = ''
        Directions to translate mail in, each a local model of 300 to 600 MB. Two of them join
        through English, so `fr-en` and `en-it` also translate French to Italian.
      '';
    };
    startOnLogin = lib.mkEnableOption ''
      starting Mailstronaut without a window in the native graphical session.
      The native configuration must also enable background operation
    '';
  };

  config = lib.mkIf cfg.enable (
    lib.mkMerge [
      {
        home.packages = [
          cfg.package
        ]
        ++ cfg.dictionaries
        ++ map (
          direction: self.legacyPackages.${pkgs.stdenv.hostPlatform.system}.translations.${direction}
        ) cfg.translations;
        xdg.configFile = lib.mapAttrs' (
          name: theme:
          lib.nameValuePair "mailstronaut/themes/${name}.nix" {
            source =
              if lib.isAttrs theme && !lib.isDerivation theme then
                pkgs.writeText "mailstronaut-theme.nix" (lib.generators.toPretty { } theme)
              else
                theme;
          }
        ) cfg.themes;
      }
      (lib.mkIf (!cfg.mutableSettings) {
        xdg.configFile."mailstronaut/config.nix".source = native true;
      })
      (lib.mkIf (cfg.keymap != null) {
        xdg.configFile."mailstronaut/keymap.nix".source = pkgs.writeText "mailstronaut-keymap.nix" (
          managedHeader + lib.generators.toPretty { } cfg.keymap
        );
      })
      (lib.mkIf cfg.mutableSettings {
        # Reconcile against the previous managed source before HM unlinks it.
        home.activation.mailstronautSettings =
          lib.hm.dag.entryBetween [ "linkGeneration" ] [ "writeBoundary" ]
            ''
              run ${lib.getExe cfg.package} config reconcile \
                --declared ${native false} \
                --path ${lib.escapeShellArg configPath}
            '';
      })
      (lib.mkIf cfg.startOnLogin {
        systemd.user.services.mailstronaut = {
          Unit = {
            Description = "Mailstronaut background mail and reminders";
            After = [ "graphical-session-pre.target" ];
            PartOf = [ "graphical-session.target" ];
            ConditionEnvironment = "WAYLAND_DISPLAY";
          };
          Service = {
            Type = "exec";
            ExecStart = ''${lib.getExe cfg.package} --background --config "${systemdConfigPath}"'';
            Restart = "on-abnormal";
            RestartSec = 5;
          };
          Install.WantedBy = [ "graphical-session.target" ];
        };
      })
    ]
  );
}
