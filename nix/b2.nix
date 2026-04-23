{
  stdenvNoCC,
  lib,

  # Inputs
  python3,
  btrfs-progs,
  makeWrapper,
  ruff,
  ...
}:

stdenvNoCC.mkDerivation {
  pname = "b2";
  version = "0.0.0";

  src =
    with lib.fileset;
    toSource {
      root = ../.;
      fileset = unions [
        ../b2.py
      ];
    };

  buildInputs = [
    python3
    btrfs-progs
  ];

  nativeBuildInputs = [
    ruff
    makeWrapper
  ];

  doCheck = true;
  checkPhase = ''
    runHook preCheck
    ruff check ./b2.py
    runHook postCheck
  '';

  dontConfigure = true;
  dontBuild = true;

  installPhase = ''
    runHook preInstall

    install -Dm755 ./b2.py $out/bin/b2
    wrapProgram $out/bin/b2 \
      --prefix PATH : ${lib.makeBinPath [ btrfs-progs ]}

    runHook postInstall
  '';

  meta = {
    description = ''
      An incremental backup system based on BTRFS subvolumes.
    '';

    mainProgram = "b2";
    platforms = lib.platforms.all;
  };
}
