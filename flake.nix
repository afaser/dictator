{
  description = "Dictator";

  inputs.nixpkgs.url = "nixpkgs";

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs { inherit system; };
      lib = pkgs.lib;
      cargoToml = lib.importTOML ./Cargo.toml;
      version = cargoToml.package.version;
      nativeBuildInputs = with pkgs; [ pkg-config ];
      buildInputs = with pkgs; [
        gtk4
        glib
        cairo
        sqlite
        pipewire
        wayland
        wayland-protocols
        libxkbcommon
        llvmPackages.libclang
        glibc.dev
      ];
      runtimeDependencies = with pkgs; [
        gtk4
        glib
        pango
        gdk-pixbuf
        cairo
        graphene
        sqlite
        pipewire
        wayland
        libxkbcommon
        stdenv.cc.cc.lib
      ];
      devTools = with pkgs; [
        cargo
        rustc
        rustfmt
        clippy
        niri
        foot
        alacritty
        dbus
        pipewire
        wireplumber
        wl-clipboard
        wtype
        wayland-utils
        jq
        sqlite
        python3
        xvfb
        weston
        mesa
        libX11
        libXcursor
        libXext
        libXi
        libXinerama
        libXrandr
        libXrender
        libxcb
      ];
      sourceFiles = pkgs.lib.fileset.toSource {
        root = ./.;
        fileset = pkgs.lib.fileset.unions [
          ./Cargo.toml
          ./Cargo.lock
          ./src
          ./migrations
        ];
      };
      mkReleasePackage = import ./nix/release-package.nix {
        inherit pkgs runtimeDependencies;
        buildInputs = runtimeDependencies;
      };
      release =
        if builtins.pathExists ./release.json
        then builtins.fromJSON (builtins.readFile ./release.json)
        else null;
      source = pkgs.rustPlatform.buildRustPackage {
        pname = "dictator";
        inherit version;
        src = sourceFiles;
        cargoLock.lockFile = ./Cargo.lock;
        nativeBuildInputs = nativeBuildInputs ++ [ pkgs.cmake ];
        buildInputs = buildInputs;
        preBuild = ''
          unset AWS_LC_SYS_USE_SYSTEM
        '';
        LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
        BINDGEN_EXTRA_CLANG_ARGS = "-isystem ${pkgs.glibc.dev}/include";
        meta = {
          description = "Local-first dictation panel for Niri/Wayland";
          mainProgram = "dictator";
          platforms = ["x86_64-linux"];
        };
      };
      packages = rec {
        inherit source;
        default =
          if release == null
          then source
          else mkReleasePackage {
            inherit (release) version;
            src = pkgs.fetchurl {
              inherit (release) url;
              hash = release.hash;
            };
          };
        dictator = default;
      };
    in {
      packages.${system} = packages;

      checks.${system} = {
        inherit (packages) source default;
      };

      apps.${system}.default = {
        type = "app";
        program = "${packages.default}/bin/dictator";
        meta = {
          description = "Local-first dictation panel for Niri/Wayland";
        };
      };

      lib.mkReleasePackage = mkReleasePackage;

      devShells.${system}.default = pkgs.mkShell {
        nativeBuildInputs = nativeBuildInputs;
        buildInputs = buildInputs ++ devTools;
        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (buildInputs ++ devTools);
        LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
        BINDGEN_EXTRA_CLANG_ARGS = "-isystem ${pkgs.glibc.dev}/include";
        __EGL_VENDOR_LIBRARY_DIRS = "${pkgs.mesa}/share/glvnd/egl_vendor.d";
        LIBGL_DRIVERS_PATH = "${pkgs.mesa}/lib/dri";
        GBM_BACKENDS_PATH = "${pkgs.mesa}/lib/gbm";
        CARGO_BUILD_JOBS = "10";
        RUST_TEST_THREADS = "10";
      };
    };
}
