{ gnome, plasma, podsFlake ? null, overridePackage ? false }:

let
  nixpkgs = builtins.fetchTarball {
    url = "https://releases.nixos.org/nixos/26.05/nixos-26.05.15439.9aa1957a9779/nixexprs.tar.xz";
    sha256 = "1vai3maiyhini3a5ln1md5y1qapmgn171a65d2s0a934p4a2i4i1";
  };
  homeManager = builtins.fetchTarball {
    url = "https://flakehub.com/f/nix-community/home-manager/0.2605.6847+rev-8427ce843886296bcba163ed3c6ed4368a676362.tar.gz";
    sha256 = "1hy779fmnzmih2n7splgg0458mf53vsir6zbilhl2lsj992qix67";
  };

  pkgs = import nixpkgs { };
  inherit (import "${homeManager}/modules" {
    inherit pkgs;
    configuration = {
      imports = [
        (if podsFlake == null then ../packaging/nix/home-manager.nix else podsFlake.homeManagerModules.default)
      ];
      home.username = "pods-check";
      home.homeDirectory = "/home/pods-check";
      home.stateVersion = "25.05";
      services.pods = {
        enable = true;
        gnomeExtension.enable = gnome;
        plasmaWidget.enable = plasma;
        package = pkgs.lib.mkIf overridePackage pkgs.hello;
      };
    };
  }) config;

  expected = pkgs.lib.genAttrs (
    pkgs.lib.optional gnome "gnome-shell/extensions/pods@superwhisper.com"
    ++ pkgs.lib.optional plasma "plasma/plasmoids/com.superwhisper.pods"
  ) (name: {
    source = "${config.services.pods.package}/share/${name}";
    target = ".local/share/${name}";
  });
  actual = builtins.mapAttrs (_: file: {
    source = toString file.source;
    inherit (file) target;
  }) (pkgs.lib.filterAttrs (_: file: file.enable) config.xdg.dataFile);

  flakePackages = podsFlake.packages.${pkgs.stdenv.hostPlatform.system};
  overlayPackage = (pkgs.extend podsFlake.overlays.default).pods;
  channel = (builtins.fromTOML (builtins.readFile ../rust-toolchain.toml)).toolchain.channel;
  usesPinnedRust = package:
    builtins.any (input: (input.pname or "") == "rust-minimal" && input.version == channel)
      package.nativeBuildInputs;
in
assert podsFlake == null || (
  assert usesPinnedRust flakePackages.pods || throw "flake package must use Rust ${channel}";
  assert flakePackages.default.drvPath == flakePackages.pods.drvPath || throw "default flake package must be Pods";
  assert usesPinnedRust overlayPackage || throw "overlay package must use Rust ${channel}";
  assert config.services.pods.package.drvPath == (if overridePackage then pkgs.hello else flakePackages.pods).drvPath
    || throw "Home Manager must use the flake package by default and honor a package override";
  true
);
# Force the generation as a switch would, without building it.
builtins.seq config.home.activationPackage.drvPath (
  if actual == expected then true
  else throw "expected data files ${builtins.toJSON expected}, got ${builtins.toJSON actual}"
)
