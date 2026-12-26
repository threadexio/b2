{
  self,
  ...
}@flake-args:

{
  config,
  pkgs,
  lib,
  ...
}@module-args:

let
  inherit (import ./utils.nix flake-args module-args)
    escapePath
    ;

  volumeSubmodule =
    {
      lib,
      name,
      ...
    }:
    with lib;
    {
      options = {
        enable = lib.mkOption {
          type = types.bool;
          default = true;
        };

        name = mkOption {
          description = ''
            Name of this volume. (read-only)
          '';

          type = types.str;
          default = escapePath name;
          readOnly = true;
        };

        path = mkOption {
          description = ''
            Volume path.
          '';

          type = types.str;
          default = name;
          example = "/var/lib/myservice";
        };

        remotes = mkOption {
          description = ''
            Send snapshots of this volume to these remotes.
          '';

          type = types.listOf types.str;
          example = [ "s3" ];
        };

        levels = mkOption {
          description = ''
            Snapshot the volume on these levels.
          '';

          type = types.attrsOf (types.submodule levelSubmodule);
        };

        gc = {
          enable = lib.mkOption {
            description = ''
              Enable garbage collection of old snapshots.
            '';

            type = types.bool;
            default = false;
          };

          on = mkOption {
            description = ''
              Run garbage collection on this calendar event.

              Accepts `systemd` calendar events. See `systemd.time(7)`.
            '';
          };

          since = mkOption {
            description = ''
              Delete snapshots taken after this point in time.
            '';

            type = types.nullOr types.str;
            default = null;
          };

          until = mkOption {
            description = ''
              Delete snapshots taken before this point in time.
            '';

            type = types.nullOr types.str;
            default = null;
          };
        };

        repair = {
          enable = lib.mkOption {
            description = ''
              Enable automatic volume repairs.
            '';

            type = types.bool;
            default = false;
          };

          on = mkOption {
            description = ''
              Run repairs on this calendar event.

              Accepts `systemd` calendar events. See `systemd.time(7)`.
            '';
          };
        };
      };
    };

  levelSubmodule =
    {
      lib,
      name,
      ...
    }:
    with lib;
    {
      options = {
        level = mkOption {
          description = ''
            Level of the snapshot;
          '';

          type = types.ints.unsigned;
          default = toIntBase10 name;
          example = 1;
        };

        on = mkOption {
          description = ''
            Snapshot on this calendar event.

            Accepts `systemd` calendar events. See `systemd.time(7)`.
          '';

          type = types.str;
          example = "Mon *-*-* 00:00:00";
        };
      };
    };

  remoteSubmodule =
    {
      lib,
      name,
      ...
    }:
    with lib;
    {
      options = {
        enable = lib.mkOption {
          type = types.bool;
          default = true;
        };

        name = mkOption {
          description = ''
            Name of this remote. (read-only)
          '';

          type = types.str;
          default = name;
          readOnly = true;
        };

        type = mkOption {
          description = ''
            Type of this remote.
          '';

          type = types.enum [ "exec" "file" ];
        };

        settings = mkOption {
          type = types.submodule {
            freeformType = toml.type;
            options = { };
          };

          default = { };
        };
      };
    };

  volumes = lib.filter (lib.getAttr "enable") (lib.attrValues cfg.volumes);
  perVolume = f: map f volumes;
  perLevel = volume: f: map f (lib.attrValues volume.levels);
  perVolumeLevel = f: lib.flatten (perVolume (volume: perLevel volume (f volume)));

  remotes = lib.filter (lib.getAttr "enable") (lib.attrValues cfg.remotes);
  perRemote = f: map f remotes;

  toml = pkgs.formats.toml { };
  configFile = toml.generate "b2.toml" (
    lib.recursiveUpdate {
      remote = lib.listToAttrs (
        perRemote (
          remote:
          lib.nameValuePair remote.name (
            remote.settings
            // {
              inherit (remote)
                name
                type
                ;
            }
          )
        )
      );

      volume = perVolume (volume: {
        inherit (volume)
          path
          remotes
          ;
      });
    } cfg.settings
  );

  cfg = config.services.b2;
in

{
  options = with lib; {
    services.b2 = {
      enable = mkEnableOption "b2 increamental backup service";

      package = mkOption {
        description = ''
          The `b2` package to use.
        '';

        type = types.package;
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.b2;
      };

      settings = mkOption {
        type = types.submodule {
          freeformType = toml.type;
          options = { };
        };

        default = { };
      };

      volumes = mkOption {
        type = types.attrsOf (types.submodule volumeSubmodule);
        default = { };
      };

      remotes = mkOption {
        type = types.attrsOf (types.submodule remoteSubmodule);
        default = { };
      };
    };
  };

  config = lib.mkIf cfg.enable {
    assertions =
      [ ]
      ++ (
        let
          remoteNames = map (lib.getAttr "name") remotes;
        in
        perVolume (
          volume:
          let
            missing = lib.subtractLists remoteNames volume.remotes;
          in
          {
            assertion = lib.length missing == 0;
            message = "the following remotes are not defined: ${lib.concatStringsSep " " (lib.unique missing)}";
          }
        )
      );

    systemd.timers =
      lib.listToAttrs (
        perVolumeLevel (
          volume: level:
          lib.nameValuePair "b2-snapshot-${escapePath volume.path}-${toString level.level}" {
            description = "Snapshot ${volume.path} at level ${toString level.level}";
            wantedBy = [ "timers.target" ];

            timerConfig = {
              OnCalendar = level.on;
              Persistent = true;
            };
          }
        )
      )
      // (lib.listToAttrs (
        lib.remove null (
          perVolume (
            volume:
            if !volume.gc.enable then
              null
            else
              lib.nameValuePair "b2-gc-${escapePath volume.path}" {
                description = "Garbage collection on ${volume.path}";
                wantedBy = [ "timers.target" ];

                timerConfig = {
                  OnCalendar = volume.gc.on;
                  Persistent = true;
                };
              }
          )
        )
      ))
      // (lib.listToAttrs (
        lib.remove null (
          perVolume (
            volume:
            if !volume.repair.enable then
              null
            else
              lib.nameValuePair "b2-repair-${escapePath volume.path}" {
                description = "Repair volume ${volume.path}";
                wantedBy = [ "timers.target" ];

                timerConfig = {
                  OnCalendar = volume.repair.on;
                  Persistent = true;
                };
              }
          )
        )
      ));

    systemd.services =
      lib.listToAttrs (
        perVolumeLevel (
          volume: level:
          lib.nameValuePair "b2-snapshot-${escapePath volume.path}-${toString level.level}" {
            description = "Snapshot ${volume.path} at level ${toString level.level}";
            after = [ "${escapePath volume.path}.mount" ];
            requires = [ "${escapePath volume.path}.mount" ];

            serviceConfig = {
              Type = "oneshot";
              RemainAfterExit = false;

              ExecStart = "${lib.getExe cfg.package} --config ${lib.escapeShellArg configFile} snapshot --volume ${lib.escapeShellArg volume.path} --level ${lib.escapeShellArg level.level}";

              UMask = "0027";
              WorkingDirectory = "/var/lib/b2";

              StateDirectory = "b2";
              StateDirectoryMode = "0750";

              StandardInput = "null";
              StandardOutput = "journal";
              StandardError = "journal";
            };
          }
        )
      )
      // (lib.listToAttrs (
        lib.remove null (
          perVolume (
            volume:
            if !volume.gc.enable then
              null
            else
              lib.nameValuePair "b2-gc-${escapePath volume.path}" {
                description = "Garbage collection on ${volume.path}";
                after = [ "${escapePath volume.path}.mount" ];
                requires = [ "${escapePath volume.path}.mount" ];

                serviceConfig = {
                  Type = "oneshot";
                  RemainAfterExit = false;

                  ExecStart =
                    "${lib.getExe cfg.package} --config ${lib.escapeShellArg configFile} gc --volume ${lib.escapeShellArg volume.path}"
                    + (lib.optionalString (!isNull volume.gc.since) " --since ${lib.escapeShellArg volume.gc.since}")
                    + (lib.optionalString (!isNull volume.gc.until) " --until ${lib.escapeShellArg volume.gc.until}");

                  StateDirectory = "b2";
                  StateDirectoryMode = "0750";

                  StandardInput = "null";
                  StandardOutput = "journal";
                  StandardError = "journal";
                };
              }
          )
        )
      ))
      // (lib.listToAttrs (
        lib.remove null (
          perVolume (
            volume:
            if !volume.repair.enable then
              null
            else
              lib.nameValuePair "b2-repair-${escapePath volume.path}" {
                description = "Repair volume ${volume.path}";
                after = [ "${escapePath volume.path}.mount" ];
                requires = [ "${escapePath volume.path}.mount" ];

                serviceConfig = {
                  Type = "oneshot";
                  RemainAfterExit = false;

                  ExecStart = "${lib.getExe cfg.package} --config ${lib.escapeShellArg configFile} repair --volume ${lib.escapeShellArg volume.path}";

                  StateDirectory = "b2";
                  StateDirectoryMode = "0750";

                  StandardInput = "null";
                  StandardOutput = "journal";
                  StandardError = "journal";
                };
              }
          )
        )
      ));
  };
}
