{
  mkShell,
  rustToolchain,
  sqlite,
  ...
}:

mkShell {
  packages = [
    rustToolchain
    sqlite
  ];
}
