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
  # Key names mirror the Rust config schema (crates/model/src/config.rs), the source of truth.
  configKeys = {
    ui = [
      "theme"
      "font_size"
      "review_batch_size"
      "show_keyboard_hints"
      "reduce_motion"
      "math_syntax"
    ];
    scheduler = [
      "desired_retention"
      "auto_optimize"
      "params"
      "decay"
      "last_optimized"
      "reviews_since"
    ];
    sync = [
      "enabled"
      "auto_sync"
      "username"
      "key_file"
      "retries"
      "backoff_ms"
    ];
    study = [
      "leech_enabled"
    ];
    shortcuts = [
      "show_answer"
      "again"
      "hard"
      "good"
      "easy"
      "suspend"
      "bury"
      "flip_card"
      "study_again"
      "next_deck"
      "edit_card"
      "end_session"
      "browse"
      "add_card"
      "decks"
      "note_types"
      "tags"
      "statistics"
      "settings"
      "reload"
      "undo"
      "shortcuts"
      "save_note"
    ];
    backup = [
      "enabled"
      "keep"
    ];
    defaults = [
      "rollover"
      "new_per_day"
      "reviews_per_day"
    ];
  };

  # config.toml is snake_case, so a camelCase or misspelled key stops the build
  # instead of reaching Ranki, which would only warn and use the default.
  unknownKeys = settings: let
    sectionKeys = name:
      if builtins.isAttrs (settings.${name} or null)
      then builtins.attrNames settings.${name}
      else [];
    wrongKeys = name:
      map (key: "${name}.${key}") (
        builtins.filter (key: !builtins.elem key (configKeys.${name} or [])) (
          sectionKeys name
        )
      );
    wrongSections =
      builtins.filter (name: !(builtins.hasAttr name configKeys)) (builtins.attrNames settings);
  in
    wrongSections ++ builtins.concatMap wrongKeys (builtins.attrNames settings);

  # The option type checks definitions, which still hold a nested `mkIf` as a
  # property set, so the names are checked on the merged value the file is
  # rendered from.
  checkKeys = settings: let
    unknown = unknownKeys settings;
  in
    if unknown == []
    then settings
    else throw "programs.ranki.settings: ${lib.concatStringsSep ", " unknown} not found in config.toml; use the snake_case names";

  # Ranges mirror the Rust config validator (crates/model/src/config.rs), the source of truth.
  validSettings = settings: let
    section = name:
      if builtins.isAttrs (settings.${name} or null)
      then settings.${name}
      else {};
    ui = section "ui";
    scheduler = section "scheduler";
    sync = section "sync";
    defaults = section "defaults";
    syncAuto = sync.auto_sync or null;
    syncKey = sync.key_file or null;
    backup = section "backup";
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
    && validOrNull (value: builtins.isFloat value && value >= 0.7 && value <= 0.99) (
      scheduler.desired_retention or null
    )
    && validOrNull (value: builtins.isInt value && value >= 0 && value <= 23) (
      defaults.rollover or null
    )
    && validOrNull (value: builtins.isInt value && value >= 0 && value <= 9999) (
      defaults.new_per_day or null
    )
    && validOrNull (value: builtins.isInt value && value >= 0 && value <= 9999) (
      defaults.reviews_per_day or null
    )
    && validOrNull builtins.isBool syncAuto
    && validOrNull (value: builtins.isString value || builtins.isPath value) syncKey
    && ((settings.sync or null) == null || builtins.isAttrs settings.sync)
    && validOrNull builtins.isBool (backup.enabled or null)
    && validOrNull (value: builtins.isInt value && value >= 0 && value <= 99) (
      backup.keep or null
    )
    && ((settings.backup or null) == null || builtins.isAttrs settings.backup);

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

  # A path value would be copied into the world-readable store; the TOML writer
  # only needs the path text, which points at the original secret.
  normalizeKey = settings: let
    sync = settings.sync or {};
  in
    if builtins.isAttrs sync && builtins.isPath (sync.key_file or null)
    then
      settings
      // {
        sync = sync // {key_file = toString sync.key_file;};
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
        defaults.rollover = 4;
        sync.auto_sync = true;
        sync.key_file = "/run/agenix/anki/sync-key";
        backup.enabled = true;
        backup.keep = 10;
      };
      description = ''
        Freeform TOML attribute set written to ~/.config/ranki/config.toml.
        Sections and keys are the ones Ranki reads from that file, in snake_case:
        ui, scheduler, sync, study, shortcuts, backup, and defaults. An unknown key fails
        the build.
        `ui.math_syntax` is "latex" or "typst" and sets how math is written in
        note fields.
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
          normalizeKey (normalizeFont (checkKeys cfg.settings))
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
