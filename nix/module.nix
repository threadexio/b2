{
  self,
  pkgs,
  ...
}:

{
  config,
  lib,
  ...
}:
with lib;

let
  cfg = config.services.b2;

  replaceStringsUntil =
    a: b: s:
    let
      r = replaceStrings a b s;
    in
    if r == s then s else shorten a b r;

  escapeSubvolPath =
    path:
    let
      path' = replaceStrings [ " " "/" ] [ "_" "-" ] path;
      path'' = replaceStringsUntil [ "--" ] [ "-" ] path';
    in
    removePrefix "-" (removeSuffix "-" path'');

  optionsSubmodule = {
    services.btrfs-backup = {
      enable = mkEnableOption "b2 incremental backup service";

      package = mkOption {
        description = ''
          The `b2` package to use.
        '';

        type = types.package;
        default = pkgs.b2;
      };

      volumes = mkOption {
        description = ''
          BTRFS subvolumes to backup.
        '';

        type = types.attrsOf (types.submodule volumeSubmodule);
        default = { };
      };

      remotes = mkOption {
        description = ''
          Remotes to send backups to.
        '';

        type = types.attrsOf (types.submodule remoteSubmodule);
        default = { };
      };
    };
  };

  volumeSubmodule =
    { config, name, ... }:
    {
      options = {
        path = mkOption {
          description = ''
            Path to the BTRFS subvolume.
          '';

          type = types.str;
          default = "${name}";
          example = "/path/to/my/subvolume";
        };

        remote = mkOption {
          description = ''
            Send backups to this remote.

            This is used as the default value for all levels of this volume. Each
            level can still override it's own remote.
          '';

          type = types.nullOr types.str;
          default = null;
          example = "s3";
        };

        levels = mkOption {
          description = ''
            Backup levels for this subvolume.
          '';

          type = types.attrsOf (
            types.submoduleWith {
              specialArgs = {
                volume = config;
              };
              modules = [ levelSubmodule ];
            }
          );
        };
      };
    };

  levelSubmodule =
    { name, volume, ... }:
    {
      options = {
        level = mkOption {
          description = ''
            Level of this backup routine.
          '';

          type = types.ints.unsigned;
          default = toIntBase10 name;
          example = 1;
        };

        remote = mkOption {
          description = ''
            Send backups of this level to this remote.
          '';

          type = types.str;
          default = volume.remote;
          example = "s3";
        };

        interval = mkOption {
          description = ''
            Backup interval for this level.

            Accepts `systemd` calendar events. See `systemd.time(7)`.
          '';

          type = types.str;
          example = "Mon *-*-* 00:00:00";
        };
      };
    };

  remoteSubmodule =
    { name, ... }:
    {
      options = {
        name = mkOption {
          description = ''
            The name of the remote. (read-only)
          '';

          type = types.str;
          default = name;
          readOnly = true;
        };

        send = mkOption {
          description = ''
            The path to a program responsible to sending the given snapshot to the
            remote.

            It is possible to customize the invocation of this program with the
            following:

            - `{{ name }}`: the snapshot name
            - `{{ subvolume }}`: path to the subvolume being snapshotted
            - `{{ timestamp }}`: timestamp of the snapshot (ISO8601 format)
            - `{{ level }}`: level of the snapshot on the differential tree
          '';

          type = types.listOf types.str;
          example = [
            "/var/lib/b2/upload-to-s3"
            "/backups/{{ name }}"
          ];
        };
      };
    };

  allVolumeLevels = flatten (
    map (volume: map (level: { inherit volume level; }) (attrValues volume.levels)) (
      attrValues cfg.volumes
    )
  );
in

{
  options = optionsSubmodule;

  config = mkIf cfg.enable {
    assertions = [
      (
        let
          availableRemotes = map (remote: remote.name) (attrValues cfg.remotes);
          usedRemotes = flatten (
            map (
              { volume, level }: [ level.remote ] ++ (optional (volume.remote != null) volume.remote)
            ) allVolumeLevels
          );

          unknownRemotes = subtractLists availableRemotes usedRemotes;
        in
        {
          assertion = length unknownRemotes == 0;
          message = "the following remotes are not known: ${concatStringsSep ", " (unique unknownRemotes)}";
        }
      )
    ];

    systemd.timers = listToAttrs (
      map (
        { volume, level }:
        nameValuePair "b2-snapshot-${escapeSubvolPath volume.path}-${toString level.level}" {
          description = "Snapshot ${volume.path} at level ${toString level.level}";
          wantedBy = [ "timers.target" ];

          timerConfig = {
            OnCalendar = level.interval;
            Persistent = true;
          };
        }
      ) allVolumeLevels
    );

    systemd.services = listToAttrs (
      map (
        { volume, level }:
        nameValuePair "b2-snapshot-${escapeSubvolPath volume.path}-${toString level.level}" {
          description = "Snapshot ${volume.path} level ${toString level.level}";
          after = [ "${escapeSubvolPath volume.path}.mount" ];
          requires = [ "${escapeSubvolPath volume.path}.mount" ];

          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = false;
            ExecStart = "${getExe cfg.package} ${escapeShellArg volume.path} ${escapeShellArg level.level} -- ${
              escapeShellArgs cfg.remotes."${level.remote}".send
            }";
            UMask = "0027";
            WorkingDirectory = "/var/lib/b2";
            StateDirectory = "b2";
            StateDirectoryMode = "0750";
            StandardInput = "null";
            StandardOutput = "journal";
            StandardError = "journal";
          };
        }
      ) allVolumeLevels
    );

    nixpkgs.overlays = [
      (
        final: _:
        let
          inherit (final.stdenv.hostPlatform) system;
        in
        {
          b2 = self.packages.${system}.default;
        }
      )
    ];
  };
}
