{
  self,
  pkgs,
  ...
}:

pkgs.testers.runNixOSTest {
  name = "module-test";

  nodes.machine =
    { pkgs, lib, ... }:
    {
      imports = [ self.nixosModules.default ];

      systemd.mounts = [
        {
          after = [ "mount-testing-btrfs.service" ];
          requires = [ "mount-testing-btrfs.service" ];

          type = "btrfs";
          what = "/dev/loop0";
          where = "/mnt/a";
          options = "subvol=a";
        }
        {
          after = [ "mount-testing-btrfs.service" ];
          requires = [ "mount-testing-btrfs.service" ];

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
            remote = "remote1";

            levels = {
              "0" = {
                remote = "remote2";
                interval = "1970-01-* 00:00:00";
              };
              "1" = {
                interval = "1970-01-* 00:00:00";
              };
            };
          };

          "/mnt/b" = {
            levels = {
              "0" = {
                remote = "remote1";
                interval = "1970-01-* 00:00:00";
              };
              "1" = {
                remote = "remote1";
                interval = "1970-01-* 00:00:00";
              };
              "2" = {
                remote = "remote2";
                interval = "1970-01-* 00:00:00";
              };
            };
          };
        };

        remotes = {
          remote1 = {
            send =
              let
                x = pkgs.writeShellApplication {
                  name = "save-to-tmp";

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
              [
                "${lib.getExe x}"
                "{{ name }}"
              ];
          };

          remote2 = {
            send =
              let
                x = pkgs.writeShellApplication {
                  name = "categorize";

                  runtimeInputs = with pkgs; [
                    coreutils
                    zstd
                  ];

                  text = ''
                    set -eu

                    mkdir -p "/tmp/snapshots/remote2/$1"
                    zstd > "/tmp/snapshots/remote2/$1/$2"
                  '';
                };
              in
              [
                "${lib.getExe x}"
                "{{ subvolume }}"
                "{{ name }}"
              ];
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

    machine.succeed("systemctl start b2-snapshot-mnt-a-1.service")
    sleep(1)
    assert count_files("/tmp/snapshots/remote1", r"^mnt-a\..+\.l0$") == 1

    machine.succeed("systemctl start b2-snapshot-mnt-b-0.service")
    sleep(1)
    assert count_files("/tmp/snapshots/remote1", r"^mnt-b\..+\.l0$") == 1

    sleep(2)

    machine.succeed("systemctl start b2-snapshot-mnt-a-1.service")
    sleep(1)
    assert count_files("/tmp/snapshots/remote1", r"^mnt-a\..+\.l1$") == 1

    machine.succeed("systemctl start b2-snapshot-mnt-b-1.service")
    sleep(1)
    assert count_files("/tmp/snapshots/remote1", r"^mnt-b\..+\.l1$") == 1

    sleep(2)

    machine.succeed("systemctl start b2-snapshot-mnt-b-0.service")
    sleep(1)
    assert count_files("/tmp/snapshots/remote1", r"^mnt-b\..+\.l0$") == 2

    sleep(2)

    machine.succeed("systemctl start b2-snapshot-mnt-b-2.service")
    sleep(1)
    assert count_files("/tmp/snapshots/remote2/mnt/b", r"^mnt-b\..+\.l1$") == 1

    sleep(2)

    machine.succeed("systemctl start b2-snapshot-mnt-b-2.service")
    sleep(1)
    assert count_files("/tmp/snapshots/remote2/mnt/b", r"^mnt-b\..+\.l2$") == 1

    sleep(2)

    machine.succeed("systemctl start b2-snapshot-mnt-b-2.service")
    sleep(1)
    assert count_files("/tmp/snapshots/remote2/mnt/b", r"^mnt-b\..+\.l2$") == 2
  '';
}
