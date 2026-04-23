{ inputs, ... }@args:

let
  inherit (inputs.nixpkgs) lib;

  import-test =
    path:
    let
      test = import path args;
    in
    {
      "${test.name}" = test;
    }
    // (lib.optionalAttrs (lib.hasAttr "driverInteractive" test) {
      "${test.name}-interactive" = test.driverInteractive;
    });
in

{
}

// (import-test ./module-test.nix)
