{
  self,
  pkgs,
  ...
}:

pkgs.testers.runNixOSTest {
  name = "nixos-module";

  nodes.machine =
    { pkgs, lib, ... }:
    {
      imports = [ self.nixosModules.default ];

      systemd.mounts = [
        {
          after = [ "mount-testing-btrfs.service" ];
          requires = [ "mount-testing-btrfs.service" ];
          wantedBy = [ "default.target" ];

          type = "btrfs";
          what = "/dev/loop0";
          where = "/mnt/a";
          options = "subvol=a";
        }
        {
          after = [ "mount-testing-btrfs.service" ];
          requires = [ "mount-testing-btrfs.service" ];
          wantedBy = [ "default.target" ];

          type = "btrfs";
          what = "/dev/loop0";
          where = "/mnt/b";
          options = "subvol=b";
        }
      ];

      systemd.services."mount-testing-btrfs" = {
        before = [ "default.target" ];
        requiredBy = [ "default.target" ];

        serviceConfig = {
          Type = "simple";
          Environment = [
            "PATH=${
              lib.makeBinPath (
                with pkgs;
                [
                  coreutils
                  util-linux
                  btrfs-progs
                ]
              )
            }"
          ];
        };

        script = ''
          fallocate -l 128MiB /tmp/disk.img
          losetup /dev/loop0 /tmp/disk.img
          mkfs.btrfs -L testing /tmp/disk.img

          mount --mkdir -t btrfs /dev/loop0 /mnt
          trap "umount /mnt" EXIT

          btrfs subvolume create /mnt/a
          echo "Hello world!" > /mnt/a/myfile.txt

          btrfs subvolume create /mnt/b
          echo "What's up?" > /mnt/b/convo.txt
        '';
      };

      services.b2 = {
        enable = true;

        volumes = {
          "/mnt/a" = {
            remotes = [ "remote1" ];

            levels = {
              "0".on = "1970-01-* 00:00:00";
              "1".on = "1970-01-* 00:00:00";
            };
          };

          "/mnt/b" = {
            remotes = [
              "remote1"
              "remote2"
            ];

            levels = {
              "0".on = "1970-01-* 00:00:00";
              "1".on = "1970-01-* 00:00:00";
              "2".on = "1970-01-* 00:00:00";
            };
          };
        };

        remotes = {
          remote1 =
            let
              x = pkgs.writeShellApplication {
                name = "save-size";

                runtimeInputs = with pkgs; [
                  coreutils
                ];

                text = ''
                  set -eu

                  mkdir -p /tmp/snapshots/remote1
                  wc -c > "/tmp/snapshots/remote1/$1"
                '';
              };
            in
            {
              type = "exec";

              settings = {
                program = "${lib.getExe x}";
                args = [ "{name}" ];
              };
            };

          remote2 = {
            type = "file";

            settings = {
              path = "/tmp/snapshots/remote2/{level}/{name}";
            };
          };
        };
      };

      system.stateVersion = lib.trivial.release;
    };

  testScript = ''
    from time import sleep
    import re

    def count_files(dir, pattern) -> int:
      return sum(
        map(
          lambda x: 1 if re.match(pattern=pattern, string=x) is not None else 0,
          machine.succeed(f"ls {dir}").splitlines()
        )
      )

    machine.wait_for_unit("default.target")

    machine.succeed("mkdir -p /tmp/snapshots/remote2/{0,1,2}")

    machine.succeed("systemctl start b2-snapshot-mnt-a-1.service")
    assert count_files("/tmp/snapshots/remote1", r"^mnt-a\..+\.l0$") == 1
    sleep(1)

    machine.succeed("systemctl start b2-snapshot-mnt-b-0.service")
    assert count_files("/tmp/snapshots/remote1", r"^mnt-b\..+\.l0$") == 1
    assert count_files("/tmp/snapshots/remote2/0", r"^mnt-b\..+\.l0$") == 1
    sleep(1)

    machine.succeed("systemctl start b2-snapshot-mnt-a-1.service")
    assert count_files("/tmp/snapshots/remote1", r"^mnt-a\..+\.l1$") == 1
    sleep(1)

    machine.succeed("systemctl start b2-snapshot-mnt-b-1.service")
    assert count_files("/tmp/snapshots/remote1", r"^mnt-b\..+\.l1$") == 1
    assert count_files("/tmp/snapshots/remote2/1", r"^mnt-b\..+\.l1$") == 1
    sleep(1)

    machine.succeed("systemctl start b2-snapshot-mnt-b-0.service")
    assert count_files("/tmp/snapshots/remote1", r"^mnt-b\..+\.l0$") == 2
    assert count_files("/tmp/snapshots/remote2/0", r"^mnt-b\..+\.l0$") == 2
    sleep(1)

    machine.succeed("systemctl start b2-snapshot-mnt-b-2.service")
    assert count_files("/tmp/snapshots/remote1", r"^mnt-b\..+\.l1$") == 2
    assert count_files("/tmp/snapshots/remote2/1", r"^mnt-b\..+\.l1$") == 2
    sleep(1)

    machine.succeed("systemctl start b2-snapshot-mnt-b-2.service")
    assert count_files("/tmp/snapshots/remote1", r"^mnt-b\..+\.l2$") == 1
    assert count_files("/tmp/snapshots/remote2/2", r"^mnt-b\..+\.l2$") == 1
    sleep(1)

    machine.succeed("systemctl start b2-snapshot-mnt-b-2.service")
    assert count_files("/tmp/snapshots/remote1", r"^mnt-b\..+\.l2$") == 2
    assert count_files("/tmp/snapshots/remote2/2", r"^mnt-b\..+\.l2$") == 2
    sleep(1)
  '';
}
