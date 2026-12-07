{
  description = "Duragon dev shell";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = { self, nixpkgs, rust-overlay }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (s: f (import nixpkgs {
        system = s;
        overlays = [ rust-overlay.overlays.default ];
      }));
    in {
      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            (rust-bin.stable."1.100.1".default.override {
              extensions = [ "rustfmt" "clippy" "rust-src" ];
            })
            pkg-config
            alsa-lib
            openssl
            fontconfig
            freetype
            libxkbcommon
            vulkan-loader
            wayland
            libxcb
            libX11
            libXcursor
            libXi
            libXrandr
          ];
          shellHook = ''
            export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath (with pkgs; [ libxkbcommon vulkan-loader wayland libxcb fontconfig freetype ])}:/run/opengl-driver/lib''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
          '';
        };
      });
    };
}
