{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
      rust-overlay,
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [ (import rust-overlay) ];
        };
        rustToolchain = pkgs.rust-bin.stable.latest.default.override {
          extensions = [
            "rust-src"
            "rust-analyzer"
          ];
        };
        rustPlatform = pkgs.makeRustPlatform {
          cargo = rustToolchain;
          rustc = rustToolchain;
        };

        runtimeLibs = with pkgs; [
          # Wayland & X11
          wayland
          libxkbcommon
          libx11
          libxcursor
          libxi
          libxrandr
          libxcb

          # Graphics & Fonts
          vulkan-loader
          libGL
          fontconfig
          freetype
        ];
      in
      {
        packages.default = rustPlatform.buildRustPackage {
          pname = "hyprLachs";
          version = "0.1.0";
          src = ./.;

          cargoLock.lockFile = ./Cargo.lock;

          nativeBuildInputs = with pkgs; [
            pkg-config
            llvmPackages.clang
            llvmPackages.libclang
          ];

          buildInputs =
            with pkgs;
            [
              opencv
            ]
            ++ runtimeLibs;

          postFixup = ''
            patchelf --add-rpath ${pkgs.lib.makeLibraryPath runtimeLibs} $out/bin/bgEasyLax
          '';

          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
          CLANG_PATH = "${pkgs.llvmPackages.clang}/bin/clang";

          meta = {
            description = "Makes Background image handling a breeze";
            mainProgram = "hyrpLachs";
          };
        };

        devShells.default = pkgs.mkShell {

          packages = with pkgs; [
            rofi
            cargo-edit
          ];

          inputsFrom = [
            self.packages.${system}.default
          ];

          nativeBuildInputs = [
            rustToolchain
          ];

          CARGO = "${rustToolchain}/bin/cargo";
          RUSTC = "${rustToolchain}/bin/rustc";
          RUST_SRC_PATH = "${rustToolchain}/lib/rustlib/src/rust/library";
          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
          CLANG_PATH = "${pkgs.llvmPackages.clang}/bin/clang";
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (
            runtimeLibs
            ++ [
              pkgs.opencv
              pkgs.llvmPackages.libclang.lib
            ]
          );
        };

        apps.default = {
          type = "app";
          program = "${self.packages.${system}.default}/bin/hyprLachs";
        };
      }
    );
}
