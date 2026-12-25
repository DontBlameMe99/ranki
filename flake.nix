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
  };

  outputs = {
    self,
    nixpkgs,
    crane,
    flake-utils,
    rust-overlay,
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
            || (pkgs.lib.hasSuffix ".otf" path && type == "regular")
            || (
              pkgs.lib.hasInfix "/tests/fixtures/" (toString path)
              && type == "regular"
            )
            || (
              pkgs.lib.hasInfix "/tests/parity/" (toString path)
              && type == "regular"
            )
            || (pkgs.lib.hasSuffix ".tsv" path && type == "regular")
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
            root = toString ./.;
          in
            isDirectory
            || (
              toString path
              != "${root}/Cargo.toml"
              && toString path != "${root}/Cargo.lock"
              && (
                name
                == "Cargo.toml"
                || name == "lib.rs"
                || name == "main.rs"
              )
            );
        };

        # Keep dependency artifacts across release version bumps: the version is
        # only a workspace label, so pin it in the dependency-only inputs.
        lockData = builtins.fromTOML (builtins.readFile ./Cargo.lock);
        normalizedLockData =
          lockData
          // {
            package =
              map (
                package:
                  if package ? source
                  then package
                  else package // {version = "0.0.0";}
              )
              lockData.package;
          };
        normalizedLock = (pkgs.formats.toml {}).generate "Cargo.lock" normalizedLockData;
        manifestData = builtins.fromTOML (builtins.readFile ./Cargo.toml);
        normalizedManifest = (pkgs.formats.toml {}).generate "Cargo.toml" (
          manifestData
          // {
            workspace =
              manifestData.workspace
              // {
                package = manifestData.workspace.package // {version = "0.0.0";};
              };
          }
        );
        depsSrc = pkgs.runCommand "ranki-deps-src" {} ''
          mkdir -p $out
          cp -r ${manifestSrc}/. $out/
          cp ${normalizedManifest} $out/Cargo.toml
          cp ${normalizedLock} $out/Cargo.lock
        '';

        vendoredSources = pkgs.stdenvNoCC.mkDerivation {
          # A fixed-output path is keyed by name and outputHash only, so a
          # warm store would reuse the old tree after a lockfile-only change
          # and build success would hide the stale hash. Tie the name to the
          # lockfile so a moved lock always rebuilds and mismatches loudly.
          name = "ranki-cargo-vendor-sources-${builtins.substring 0 12 (builtins.hashString "sha256" (builtins.toJSON normalizedLockData))}";
          src = depsSrc;
          nativeBuildInputs = [rustToolchain pkgs.git pkgs.cacert];
          outputHashMode = "recursive";
          outputHashAlgo = "sha256";
          outputHash = "sha256-aeMtKF2EEGz4LUFJ/Anzs3b75+PQyQbcfhq6rGMJmQ8=";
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
            cp -r vendor/. $out/
            runHook postInstall
          '';
          dontFixup = true;
        };

        # The vendor tree and its config feed the dependency build, so they must
        # not depend on the rest of the source. Files are addressed one by one
        # for that, since `./Cargo.lock` alone would drag in the whole flake
        # tree and rebuild every dependency on each edit.
        cargoLock = normalizedLock;

        vendorConfig = builtins.path {
          path = ./nix/vendor-config.py;
          name = "vendor-config.py";
        };

        commonArgs = {
          inherit src;
          # The release and performance builds already use this profile. Keeping
          # Nix builds on it lets them finish inside the CI timeout too.
          CARGO_PROFILE_RELEASE_LTO = "off";
          CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "16";
          CARGO_PROFILE_RELEASE_OPT_LEVEL = "2";
          CARGO_BUILD_JOBS = "2";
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

        cargoArtifacts = craneLib.buildDepsOnly (
          commonArgs
          // {
            src = depsSrc;
            version = "0";
            doCheck = false;
            buildPhaseCargoCommand = "cargoWithProfile build --locked";
          }
        );

        package = craneLib.buildPackage (
          commonArgs
          // {
            inherit cargoArtifacts;
            doCheck = false;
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

        checkTools = with pkgs; [
          alejandra
          cargo-audit
          cargo-deny
          cargo-tarpaulin
          comrak
          deadnix
          gitlint
          lychee
          python3Packages.pre-commit-hooks
          ripsecrets
          shellcheck
          typos
        ];
        binCargoPath = ./crates/bin/Cargo.toml;
        cargoToml = builtins.fromTOML (builtins.readFile binCargoPath);
        binName = cargoToml.package.name;
      in {
        formatter = pkgs.alejandra;
        packages.default = package;
        packages.deps = cargoArtifacts;

        apps.default = {
          type = "app";
          program = "${package}/bin/${binName}";
        };

        checks = {
          build = package;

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
              bacon
              imagemagick
            ]
            ++ checkTools;

          RUST_BACKTRACE = "1";

          # scripts/make-icons.sh draws the wordmark, whose only glyphs are
          # Comfortaa's; fontconfig would otherwise substitute another face and
          # write a wrong icon with no signal.
          FONTCONFIG_FILE = pkgs.makeFontsConf {
            fontDirectories = [pkgs.comfortaa pkgs.dejavu_fonts];
          };

          shellHook = ''
            export LD_LIBRARY_PATH="${guiLibs}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
          '';
        };

        # The interactive shell carries editors, watch, bacon and image tools,
        # which is 4.7 GiB of closure to fetch on a fresh runner before the
        # first command runs. CI needs the toolchain, the native libraries and
        # the check tools, nothing else.
        devShells.ci = craneLib.devShell {
          inputsFrom = [package];

          packages =
            [
              rustToolchain
              pkgs.pkg-config
              pkgs.cargo-nextest
              pkgs.python3
            ]
            ++ checkTools;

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
