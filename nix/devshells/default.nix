{
  mkShell,
  lib,
  rustToolchain,
  sqlite,
  llvmPackages,
  linuxHeaders,
  ...
}:

mkShell {
  packages = [
    rustToolchain
    sqlite
  ];

  LIBCLANG_PATH = lib.makeLibraryPath [ llvmPackages.libclang ];
  BINDGEN_EXTRA_CLANG_ARGS = lib.concatStringsSep " " [ "-I${linuxHeaders}/include" ];
}
