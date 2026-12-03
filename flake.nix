{
  description = "Pods AirPods control and microphone capture for Linux";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = { self, nixpkgs, rust-overlay }:
    let
      forSystems = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ];
      packageFor = pkgs:
        let
          toolchain = (pkgs.extend rust-overlay.overlays.default).rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          rustPlatform = pkgs.makeRustPlatform { cargo = toolchain; rustc = toolchain; };
        in pkgs.callPackage ./packaging/nix/package.nix { inherit rustPlatform; };
    in {
      packages = forSystems (system:
        let pods = packageFor nixpkgs.legacyPackages.${system};
        in { inherit pods; default = pods; });
      overlays.default = final: _: {
        pods = packageFor final;
      };
      homeManagerModules.default = { lib, pkgs, ... }: {
        imports = [ ./packaging/nix/home-manager.nix ];
        services.pods.package = lib.mkDefault self.packages.${pkgs.stdenv.hostPlatform.system}.pods;
      };
      checks = forSystems (system: { package = self.packages.${system}.pods; });
    };
}
