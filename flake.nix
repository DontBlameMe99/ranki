{
  description = "Rust development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    crane.url = "github:ipetkov/crane";
    flake-utils.url = "github:numtide/flake-utils";

    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    git-hooks = {
      url = "github:cachix/git-hooks.nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = {
    self,
    nixpkgs,
    crane,
    flake-utils,
    rust-overlay,
    git-hooks,
    ...
  }: let
    rankiHomeModule = import ./nix/ranki.nix self;
  in
    flake-utils.lib.eachDefaultSystem (
      system: let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [(import rust-overlay)];
        };

        rustToolchain = pkgs.rust-bin.stable.latest.minimal.override {
          extensions = [
            "rust-src"
            "rustfmt"
            "clippy"
            "rust-analyzer"
          ];
          targets = [
            "aarch64-linux-android"
            "x86_64-linux-android"
          ];
        };

        craneLib =
          (crane.mkLib pkgs).overrideToolchain rustToolchain;

        src = pkgs.lib.cleanSourceWith {
          src = ./.;
          filter = path: type:
            craneLib.filterCargoSources path type
            || (pkgs.lib.hasSuffix ".ttf" path && type == "regular")
            # The math font, embedded with `include_bytes!`.
            || (pkgs.lib.hasSuffix ".otf" path && type == "regular")
            # Tests open these from the crate's `tests/fixtures` directory, and
            # crane's own filter drops every file that is not Rust.
            || (
              pkgs.lib.hasInfix "/tests/fixtures/" (toString path)
              && type == "regular"
            )
            # The parity corpus and its MathJax recording, read by the tests.
            || (
              pkgs.lib.hasInfix "/tests/parity/" (toString path)
              && type == "regular"
            )
            # The glyph and Typst identifier tables, embedded with
            # `include_str!`.
            || (pkgs.lib.hasSuffix ".tsv" path && type == "regular")
            # The window icon, the Windows executable icon, and the
            # occlusion scene image, embedded with `include_bytes!` and
            # the build script.
            || (
              pkgs.lib.hasInfix "/assets/" (toString path)
              && type == "regular"
            )
            || (pkgs.lib.hasSuffix ".proto" path && type == "regular");
        };

        # Rune opens the audio device by `dlopen`, so the sound libraries have to
        # sit on the wrapped binary's search path like the rest of the GUI stack.
        guiLibs = pkgs.lib.makeLibraryPath [
          pkgs.wayland
          pkgs.libxkbcommon
          pkgs.vulkan-loader
          pkgs.fontconfig
          pkgs.libglvnd
          pkgs.libpulseaudio
          pkgs.alsa-lib
        ];

        # Rune's git checkout carries its own published `vendor/` copies with
        # `Cargo.toml.orig` files, which crane's per-crate vendoring cannot
        # repackage (it runs `cargo package` in each crate). One `cargo vendor`
        # pass over the lockfile copies the checkouts as they are.
        #
        # `cargo vendor` only reads the manifests and refuses a workspace member
        # that declares no target, so the crate roots come along too. Handing it
        # the whole source would give every commit a new dependency build.
        manifestSrc = pkgs.lib.cleanSourceWith {
          src = ./.;
          filter = path: type: let
            name = baseNameOf (toString path);
            isDirectory = type == "directory";
          in
            isDirectory
            || name == "Cargo.toml"
            || name == "Cargo.lock"
            || name == "lib.rs"
            || name == "main.rs";
        };

        vendoredSources = pkgs.stdenvNoCC.mkDerivation {
          # A fixed-output path is keyed by name and outputHash only, so a
          # warm store would reuse the old tree after a lockfile-only change
          # and build success would hide the stale hash. Tie the name to the
          # lockfile so a moved lock always rebuilds and mismatches loudly.
          name = "ranki-cargo-vendor-sources-${builtins.substring 0 12 (builtins.hashFile "sha256" ./Cargo.lock)}";
          src = manifestSrc;
          nativeBuildInputs = [rustToolchain pkgs.git pkgs.cacert];
          outputHashMode = "recursive";
          outputHashAlgo = "sha256";
          outputHash = "sha256-DFA7oic690ie0FAtpUcPgAZoENFllm+YkCKgLvi3PvQ=";
          SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
          impureEnvVars = pkgs.lib.fetchers.proxyImpureEnvVars;
          buildPhase = ''
            runHook preBuild
            export CARGO_HOME=$TMPDIR/cargo-home
            export GIT_CONFIG_NOSYSTEM=1
            cargo vendor --locked vendor >/dev/null
            runHook postBuild
          '';
          installPhase = ''
            runHook preInstall
            mkdir -p $out
            # Crane points its source replacement at this directory itself.
            cp -r vendor/. $out/
            runHook postInstall
          '';
          dontFixup = true;
        };

        # The vendor tree and its config feed the dependency build, so they must
        # not depend on the rest of the source. Files are addressed one by one
        # for that, since `./Cargo.lock` alone would drag in the whole flake
        # tree and rebuild every dependency on each edit.
        cargoLock = builtins.path {
          path = ./Cargo.lock;
          name = "Cargo.lock";
        };

        vendorConfig = builtins.path {
          path = ./nix/vendor-config.py;
          name = "vendor-config.py";
        };

        commonArgs = {
          inherit src;
          cargoVendorDir =
            pkgs.runCommandLocal "ranki-cargo-vendor" {
              nativeBuildInputs = [pkgs.python3];
            } ''
              mkdir -p $out
              cp -r ${vendoredSources}/. $out/
              python3 ${vendorConfig} ${cargoLock} "$out" > $out/config.toml
            '';

          strictDeps = true;
          pname = binName;
          nativeBuildInputs = [
            pkgs.pkg-config
            pkgs.libxkbcommon.dev
            pkgs.wayland
            pkgs.vulkan-loader
            pkgs.fontconfig
            pkgs.libxcb
          ];
        };

        cargoArtifacts = craneLib.buildDepsOnly commonArgs;

        package = craneLib.buildPackage (
          commonArgs
          // {
            inherit cargoArtifacts;
            # crane builds from a source copy without `.git`, so the About card
            # reads the commit from the flake instead.
            RANKI_COMMIT = self.shortRev or self.dirtyShortRev or "unknown";
            nativeBuildInputs = commonArgs.nativeBuildInputs ++ [pkgs.makeWrapper];
            postFixup = ''
              install -Dm644 ${./assets/rai.svg} \
                $out/share/icons/hicolor/scalable/apps/ranki.svg
              wrapProgram $out/bin/${binName} \
                --prefix LD_LIBRARY_PATH : "${guiLibs}"
            '';
          }
        );

        mkHook = name: entry: {
          enable = true;
          inherit name entry;
          language = "system";
          pass_filenames = false;
          stages = ["pre-push"];
        };

        hooks = git-hooks.lib.${system}.run {
          src = ./.;

          hooks = {
            alejandra.enable = true;
            deadnix.enable = true;
            flake-checker.enable = true;
            gitlint.enable = true;
            check-merge-conflicts.enable = true;
            forbid-new-submodules.enable = true;
            check-json.enable = true;
            lychee = {
              enable = true;
              stages = ["pre-push"];
            };
            comrak = {
              enable = true;
              entry = "${pkgs.comrak}/bin/comrak --inplace --extension tasklist";
            };
            ripsecrets.enable = true;
            typos = {
              enable = true;
              # The generated glyph table and oracle record TeX command names,
              # not prose.
              settings.config.files.extend-exclude = [
                "crates/math/src/glyphs.tsv"
                "crates/math/tests/parity/mathjax.json"
              ];
              settings.config.default.extend-words = {
                PN = "PN";
                # `\nin` is an amssymb alias for `\notin`, and `\hom` is the
                # TeX operator for a hom-set.
                nin = "nin";
                hom = "hom";
              };
            };
            check-toml.enable = true;
            check-yaml.enable = true;
            check-executables-have-shebangs.enable = true;
            check-added-large-files = {
              enable = true;
              # The math font is the one large file the app ships itself.
              excludes = ["^crates/math/fonts/"];
            };
            check-symlinks.enable = true;
            trim-trailing-whitespace.enable = true;
            shellcheck.enable = true;

            woodpecker-cli-lint = {
              enable = true;
              files = "\\.woodpecker/";
            };

            rustfmt = mkHook "rustfmt" "nix build .#checks.${system}.fmt --no-link --print-build-logs";
            clippy = mkHook "clippy" "nix build .#checks.${system}.clippy --no-link --print-build-logs";
            audit = mkHook "audit" "${pkgs.cargo-audit}/bin/cargo-audit audit";
            deny = mkHook "deny" "${pkgs.writeShellScript "cargo-deny-check" ''
              export PATH="${rustToolchain}/bin:${pkgs.cargo-deny}/bin:$PATH"
              exec ${pkgs.cargo-deny}/bin/cargo-deny check
            ''}";
            tarpaulin = mkHook "tarpaulin" "nix build .#checks.${system}.tarpaulin --no-link --print-build-logs";

            cargo-nextest =
              mkHook
              "cargo nextest"
              "nix build .#checks.${system}.nextest --no-link --print-build-logs";
          };
        };
        binCargoPath = ./crates/bin/Cargo.toml;
        cargoToml = builtins.fromTOML (builtins.readFile binCargoPath);
        binName = cargoToml.package.name;
      in {
        formatter = pkgs.alejandra;
        packages.default = package;

        apps.default = {
          type = "app";
          program = "${package}/bin/${binName}";
        };

        checks = {
          pre-commit = hooks;

          build = package;

          # The vendor tree is a fixed-output derivation, so nothing but
          # building it notices a lockfile that moved without its hash.
          vendor = vendoredSources;
          clippy = craneLib.cargoClippy (
            commonArgs
            // {
              inherit cargoArtifacts;
              cargoClippyExtraArgs = "--workspace --all-features --all-targets -- -D warnings";
            }
          );

          nextest = craneLib.cargoNextest (
            commonArgs
            // {
              inherit cargoArtifacts;
              partitions = 1;
              partitionType = "count";
            }
          );

          tarpaulin = craneLib.mkCargoDerivation (
            commonArgs
            // {
              inherit src cargoArtifacts;
              pname = "${binName}-tarpaulin";
              buildPhaseCargoCommand = "cargo tarpaulin --exclude-files 'crates/bench/src/*'";
              installPhase = "mkdir -p $out";
              nativeBuildInputs =
                commonArgs.nativeBuildInputs ++ [pkgs.cargo-tarpaulin];
            }
          );

          fmt = craneLib.cargoFmt {
            inherit src;
          };
        };

        devShells.default = craneLib.devShell {
          checks = self.checks.${system};
          inputsFrom = [package];

          packages = with pkgs;
            [
              rustToolchain
              pkg-config
              libxkbcommon.dev
              vulkan-loader
              fontconfig
              clang
              cargo-nextest
              cargo-watch
              cargo-audit
              cargo-deny
              cargo-tarpaulin
              bacon
              imagemagick
            ]
            ++ hooks.enabledPackages;

          RUST_BACKTRACE = "1";

          # scripts/make-icons.sh draws the wordmark, whose only glyphs are
          # Comfortaa's; fontconfig would otherwise substitute another face and
          # write a wrong icon with no signal.
          FONTCONFIG_FILE = pkgs.makeFontsConf {
            fontDirectories = [pkgs.comfortaa pkgs.dejavu_fonts];
          };

          shellHook = ''
            ${hooks.shellHook}
            export LD_LIBRARY_PATH="${guiLibs}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
          '';
        };

        # The interactive shell carries editors, coverage, git hooks and the
        # audit tools, which is 4.7 GiB of closure to fetch on a fresh runner
        # before the first command runs. CI needs the toolchain and the native
        # libraries, nothing else.
        devShells.ci = craneLib.devShell {
          inputsFrom = [package];

          packages = [
            rustToolchain
            pkgs.pkg-config
            pkgs.cargo-nextest
          ];

          RUST_BACKTRACE = "1";

          shellHook = ''
            export LD_LIBRARY_PATH="${guiLibs}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
          '';
        };
      }
    )
    // {
      homeManagerModules.default = rankiHomeModule;
      homeModules = rec {
        default = rankiHomeModule;
        ranki = default;
      };
    };
}
