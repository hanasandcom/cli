{
  description = "Hanasand CLI";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/cd4ea8d57de1";

  outputs = { self, nixpkgs }:
    let
      release = builtins.fromJSON (builtins.readFile ./nix-assets.json);
      arches = { x86_64-linux = "amd64"; aarch64-linux = "arm64"; };
      each = f: builtins.mapAttrs f arches;
    in {
      packages = each (system: arch:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          name = "hanasand-linux-${arch}";
          src = builtins.fetchurl {
            url = "https://hanasand.com/cli-releases/${release.version}/${name}";
            sha256 = release.assets.${name}.sha256;
          };
          cli = pkgs.runCommand "hanasand-${release.version}" {
            meta.mainProgram = "hanasand";
          } ''
            install -Dm755 ${src} "$out/bin/hanasand"
            ln -s hanasand "$out/bin/chat"
            test "$("$out/bin/chat" --version)" = "${release.version}"
          '';
        in { default = cli; hanasand = cli; });
      apps = each (system: _: {
        default = { type = "app"; program = "${self.packages.${system}.default}/bin/hanasand"; };
      });
      homeManagerModules.default = { config, pkgs, lib, ... }: {
        options.programs.hanasand.enable = lib.mkEnableOption "Hanasand CLI";
        config = lib.mkIf config.programs.hanasand.enable {
          home.packages = [ self.packages.${pkgs.stdenv.hostPlatform.system}.default ];
        };
      };
    };
}
