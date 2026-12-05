{
  stdenv,
  craneLib,
  lib,

  # Inputs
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

    buildInputs = [ ];

    nativeBuildInputs = [ ] ++ (lib.optionals stdenv.hostPlatform.isDarwin [ libiconv ]);

    meta = {
      description = manifest.package.description or null;
    };
  };

  cargoArtifacts = craneLib.buildDepsOnly commonArgs;
in

craneLib.buildPackage (commonArgs // { inherit cargoArtifacts; })
