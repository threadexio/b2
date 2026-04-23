{
  description = "b2";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs?ref=nixpkgs-unstable";

    flake-compat = {
      url = "github:NixOS/flake-compat";
      flake = false;
    };
  };

  outputs =
    { self, nixpkgs, ... }@inputs:
    let
      inherit (nixpkgs) lib;

      perSystem = f: lib.genAttrs lib.systems.flakeExposed f;

      perSystem' =
        f:
        perSystem (
          system:
          let
            pkgs = import nixpkgs { inherit system; };
          in
          f pkgs
        );

    in
    {
      formatter = perSystem' (pkgs: pkgs.nixfmt-tree);

      packages = perSystem' (
        pkgs:
        let
          b2 = pkgs.callPackage ./nix/b2.nix { };
        in
        {
          default = b2;
          inherit b2;
        }
      );

      devShells = perSystem' (pkgs: {
        default = pkgs.callPackage ./nix/devshell.nix { };
      });

      nixosModules.default = import ./nix/module.nix { inherit self; };
      checks = perSystem' (pkgs: import ./nix/tests { inherit self inputs pkgs; });
    };
}
