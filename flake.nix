{
  description = "Renzora engine development shell";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = import nixpkgs { inherit system; };

        runtimeLibs = with pkgs; [
          stdenv.cc.cc.lib
          xorg.libX11
          xorg.libXi
          xorg.libXcursor
          xorg.libXrandr
          xorg.libXinerama
          wayland
          libxkbcommon
          alsa-lib
          systemd
          vulkan-loader
          fontconfig
        ];
      in
      {
        devShells.default = pkgs.mkShell {
          nativeBuildInputs = with pkgs; [
            pkg-config
            clang
            mold
          ];

          buildInputs = with pkgs; [
            xorg.libX11
            xorg.libXi
            xorg.libXcursor
            xorg.libXrandr
            xorg.libXinerama
            wayland
            libxkbcommon
            alsa-lib
            systemd
            vulkan-loader
            openssl
            fontconfig
          ];

          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
        };
      });
}
