{
  stdenv,
  craneLib,
  lib,

  # Inputs
  pkg-config,
  sqlite,
  libiconv,
  ...
}:

let
  manifest = lib.importTOML ../../Cargo.toml;

  commonArgs = {
    pname = manifest.package.name;
    inherit (manifest.package) version;

    src = craneLib.cleanCargoSource ./../..;
    strictDeps = true;

    buildInputs = [
      sqlite
    ];

    nativeBuildInputs = [
      pkg-config
      sqlite.dev
    ]
    ++ (lib.optionals stdenv.hostPlatform.isDarwin [ libiconv ]);

    meta = {
      description = manifest.package.description or null;
    };
  };

  cargoArtifacts = craneLib.buildDepsOnly commonArgs;
in

craneLib.buildPackage (commonArgs // { inherit cargoArtifacts; })
