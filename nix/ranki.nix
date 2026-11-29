self: {
  config,
  lib,
  pkgs,
  ...
}: let
  cfg = config.programs.ranki;
  tomlFormat = pkgs.formats.toml {};
  hasConfig = cfg.settings != {};

  validOrNull = predicate: value: value == null || predicate value;
  # Ranges mirror the Rust config validator (crates/model/src/config.rs), the source of truth.
  validSettings = settings: let
    section = name:
      if builtins.isAttrs (settings.${name} or null)
      then settings.${name}
      else {};
    ui = section "ui";
    scheduler = section "scheduler";
    sync = section "sync";
    syncAuto = sync.auto_sync or (sync.autoSync or null);
    syncKey = sync.key_file or (sync.keyFile or null);
  in
    validOrNull (value: builtins.elem value ["dark" "light" "system"]) (
      ui.theme or null
    )
    && validOrNull (
      value: (builtins.isFloat value || builtins.isInt value) && value >= 8.0 && value <= 40.0
    ) (
      ui.font_size or null
    )
    && validOrNull (value: builtins.isInt value && value >= 1 && value <= 500) (
      ui.review_batch_size or null
    )
    && validOrNull builtins.isBool (ui.show_keyboard_hints or null)
    && validOrNull (value: builtins.elem value ["latex" "typst"]) (
      ui.math_syntax or null
    )
    && validOrNull (value: builtins.isFloat value && value >= 0.5 && value <= 0.999) (
      scheduler.desired_retention or null
    )
    && validOrNull builtins.isBool syncAuto
    && validOrNull (value: builtins.isString value || builtins.isPath value) syncKey
    && ((settings.sync or null) == null || builtins.isAttrs settings.sync);

  # Anki's Home Manager module uses camelCase; the TOML schema uses snake_case.
  normalizeSync = settings: let
    sync = settings.sync or {};
    pick = canonical: alias:
      if builtins.hasAttr canonical sync
      then sync.${canonical}
      else sync.${alias} or null;
    auto = pick "auto_sync" "autoSync";
    key = pick "key_file" "keyFile";
  in
    if !builtins.isAttrs (settings.sync or null) || sync == {}
    then settings
    else
      settings
      // {
        sync =
          builtins.removeAttrs sync ["autoSync" "keyFile"]
          // lib.optionalAttrs (auto != null) {auto_sync = auto;}
          // lib.optionalAttrs (key != null) {key_file = toString key;};
      };

  # tomlFormat writes integers as integers; the Rust config reads font_size as an f32.
  normalizeFont = settings: let
    ui = settings.ui or {};
  in
    if builtins.isAttrs ui && builtins.isInt (ui.font_size or null)
    then
      settings
      // {
        ui = ui // {font_size = ui.font_size * 1.0;};
      }
    else settings;
in {
  options.programs.ranki = {
    enable = lib.mkEnableOption "Ranki";

    package = lib.mkOption {
      type = lib.types.nullOr lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "ranki.packages.<system>.default";
      description = "Ranki package. Null uses an externally installed binary.";
    };

    settings = lib.mkOption {
      type = lib.types.addCheck tomlFormat.type validSettings;
      default = {};
      example = {
        ui.theme = "system";
        ui.font_size = 16.0;
        ui.review_batch_size = 20;
        ui.show_keyboard_hints = true;
        ui.math_syntax = "latex";
        scheduler.desired_retention = 0.9;
        sync.auto_sync = true;
        sync.key_file = "/run/agenix/anki/sync-key";
      };
      description = ''
        Freeform TOML attribute set written to ~/.config/ranki/config.toml.
        Recognized sections are ui, scheduler, and sync. `ui.math_syntax` is
        "latex" or "typst" and sets how math is written in note fields. Sync
        keys accept the
        camelCase aliases autoSync and keyFile, like Anki's Home Manager module.
      '';
    };

    desktopEntry = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Install a freedesktop desktop entry for Ranki.";
    };

    forceConfig = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Replace an existing unmanaged config.toml at activation.";
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = lib.mkIf (cfg.package != null) [cfg.package];

    xdg.configFile."ranki/config.toml" = lib.mkIf hasConfig {
      source = tomlFormat.generate "ranki-config.toml" (
        lib.filterAttrsRecursive (_: v: v != null) (
          normalizeFont (normalizeSync cfg.settings)
        )
      );
      force = cfg.forceConfig;
    };

    xdg.desktopEntries.ranki = lib.mkIf cfg.desktopEntry {
      name = "Ranki";
      exec =
        if cfg.package == null
        then "ranki gui"
        else "${cfg.package}/bin/ranki gui";
      comment = "Anki-compatible flashcards";
      terminal = false;
      categories = ["Education"];
      icon = "ranki";
    };
  };
}
