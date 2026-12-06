{
  description = "Pass a keyboard or mouse through an emulated Bluetooth device";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      supportedSystems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs supportedSystems;
    in
    {
      packages = forAllSystems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          bluekey = pkgs.callPackage ./nix/package.nix {
            src = pkgs.lib.cleanSource ./.;
            version = "0.2.0";
          };

          default = self.packages.${system}.bluekey;
        });

      nixosModules = {
        bluekey = { config, lib, pkgs, ... }:
          let
            cfg = config.services.bluekey;
          in
          {
            options.services.bluekey = {
              enable = lib.mkEnableOption "Bluekey Bluetooth keyboard and mouse emulator daemon";

              package = lib.mkOption {
                type = lib.types.package;
                default = self.packages.${pkgs.stdenv.hostPlatform.system}.bluekey;
                description = "The bluekey package to use.";
              };
            };

            config = lib.mkIf cfg.enable {
              environment.systemPackages = [ cfg.package ];

              services.dbus.packages = [ cfg.package ];
              systemd.packages = [ cfg.package ];
              systemd.services.bluekeyd.wantedBy = [ "multi-user.target" ];

              users.users.bluekey = {
                isSystemUser = true;
                group = "bluekey";
                extraGroups = [ "input" ];
              };

              users.groups.bluekey = {};
            };
          };

        default = self.nixosModules.bluekey;
      };

      devShells = forAllSystems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          default = pkgs.mkShell {
            inputsFrom = [ self.packages.${system}.default ];
            packages = with pkgs; [
              cargo
              rustc
              rust-analyzer
              clippy
              rustfmt
            ];
          };
        });
    };
}
