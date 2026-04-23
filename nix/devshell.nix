{
  mkShellNoCC,
  callPackage,
  ...
}:

let
  b2 = callPackage ./b2.nix { };
in

mkShellNoCC {
  packages = [ ] ++ b2.buildInputs ++ b2.nativeBuildInputs;
}
