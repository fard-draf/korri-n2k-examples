{
  description = "Development shell for the korri-n2k examples";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { nixpkgs, ... }:
    let
      pkgs = nixpkgs.legacyPackages.x86_64-linux;
    in {
      devShells.x86_64-linux.default = pkgs.mkShell {
        packages = with pkgs; [
          rustup
          espup

          flip-link
          cargo-binutils
          probe-rs-tools
          espflash

          just
          zsh
          python3
          can-utils
        ];

        shellHook = ''
          # Written by espup: puts the Xtensa linker on PATH.
          if [ -f "$HOME/export-esp.sh" ]; then
            . "$HOME/export-esp.sh"
          else
            echo "ESP32-S3: run 'espup install' once, then enter this shell again." >&2
          fi
        '';
      };
    };
}
