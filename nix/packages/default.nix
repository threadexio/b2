{
  stdenv,
  craneLib,
  lib,

  # Inputs
  pkg-config,
  sqlite,
  libiconv,
  llvmPackages,
  linuxHeaders,
  ...
}:

let
  manifest = lib.importTOML ../../Cargo.toml;

  commonArgs = {
    pname = manifest.package.name;
    inherit (manifest.package) version;

    src = with lib.fileset; toSource {
      root = ./../..;

      fileset = unions [
        (craneLib.fileset.commonCargoSources ./../..)
        ./../../crates/volume/src/migrations
      ];
    };

    strictDeps = true;

    buildInputs = [
      sqlite
    ];

    nativeBuildInputs = [
      pkg-config
      sqlite.dev
    ]
    ++ (lib.optionals stdenv.hostPlatform.isDarwin [ libiconv ]);

    LIBCLANG_PATH = lib.makeLibraryPath [ llvmPackages.libclang ];
    BINDGEN_EXTRA_CLANG_ARGS = lib.concatStringsSep " " [ "-I${linuxHeaders}/include" ];

    meta = {
      description = manifest.package.description or null;
      mainProgram = "b2";
    };
  };

  cargoArtifacts = craneLib.buildDepsOnly commonArgs;
in

craneLib.buildPackage (commonArgs // { inherit cargoArtifacts; })
