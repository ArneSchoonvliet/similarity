{
  description = "similarity-ts: find duplicated code in TypeScript/JavaScript projects";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;
      # nixpkgs no longer supports Intel Macs; use install.sh there.
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = f: lib.genAttrs systems (system: f system nixpkgs.legacyPackages.${system});

      cargoToml = lib.importTOML ./crates/similarity-ts/Cargo.toml;

      package =
        { lib, rustPlatform }:
        rustPlatform.buildRustPackage {
          pname = "similarity-ts";
          inherit (cargoToml.package) version;
          # Only what the build reads, so documentation changes don't cause a rebuild.
          src = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./crates
            ];
          };
          cargoLock.lockFile = ./Cargo.lock;
          meta = {
            description = cargoToml.package.description;
            homepage = "https://github.com/ArneSchoonvliet/similarity";
            license = lib.licenses.mit;
            mainProgram = "similarity-ts";
            platforms = systems;
          };
        };
    in
    {
      packages = forAllSystems (
        system: pkgs: {
          similarity-ts = pkgs.callPackage package { };
          default = self.packages.${system}.similarity-ts;
        }
      );

      # Adds `similarity-ts` to your own nixpkgs (NixOS, home-manager, nix-darwin).
      overlays.default = final: _prev: { similarity-ts = final.callPackage package { }; };

      # `nix develop`: cargo, rustc, clippy and rustfmt for working on this repository.
      devShells = forAllSystems (
        system: pkgs: {
          default = pkgs.mkShell {
            inputsFrom = [ self.packages.${system}.similarity-ts ];
            packages = [
              pkgs.clippy
              pkgs.rustfmt
            ];
          };
        }
      );

      checks = forAllSystems (system: _pkgs: { similarity-ts = self.packages.${system}.similarity-ts; });
    };
}
