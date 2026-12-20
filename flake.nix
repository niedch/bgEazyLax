{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs =
    {
      self,
      nixpkgs,
      flake-utils,
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
      in
      {
        packages.default = pkgs.rustPlatform.buildRustPackage {
          pname = "bgEasyLax";
          version = "0.1.0";
          src = ./.;

          cargoLock.lockFile = ./Cargo.lock;

          nativeBuildInputs = with pkgs; [
            pkg-config
            clang
            llvmPackages.libclang
          ];

          buildInputs = with pkgs; [
            opencv
            qt6.qtbase
          ];

          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";

          meta = {
            description = "Real-time webcam face detection application using OpenCV";
            mainProgram = "bgEasyLax";
          };
        };

        devShells.default = pkgs.mkShell {
          inputsFrom = [ self.packages.${system}.default ];

          nativeBuildInputs = with pkgs; [
            cargo
            rustc
            rustfmt
            rust-analyzer
            pkg-config

            clang
            llvmPackages.libclang
          ];

          buildInputs = with pkgs; [
            opencv
            qt6.qtbase
          ];

          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
        };

        apps.default = {
          type = "app";
          program = "${self.packages.${system}.default}/bin/bgEasyLax";
        };
      }
    );
}

