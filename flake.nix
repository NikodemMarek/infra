{
  description = "system configuration";

  inputs = {
    nixpkgs.url = "nixpkgs/nixos-unstable";

    systems.url = "github:nix-systems/default-linux";

    hardware = {
      url = "github:nixos/nixos-hardware";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    sops-nix = {
      url = "github:Mic92/sops-nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    secrets = {
      url = "path:./secrets-stub";
      flake = false;
    };

    disko = {
      url = "github:nix-community/disko";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    home-manager = {
      url = "github:nix-community/home-manager";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    impermanence = {
      url = "github:nix-community/impermanence";
      inputs = {
        nixpkgs.follows = "nixpkgs";
        home-manager.follows = "home-manager";
      };
    };

    deploy-rs = {
      url = "github:serokell/deploy-rs";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    stylix = {
      url = "github:danth/stylix";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    hyprland = {
      url = "github:hyprwm/Hyprland";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    neovim.url = "github:NikodemMarek/neovim";

    zen-browser = {
      url = "github:youwen5/zen-browser-flake";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    outlay = {
      url = "github:NikodemMarek/outlay/feat/watch-wayland-profiles";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = {
    self,
    nixpkgs,
    systems,
    ...
  } @ inputs: let
    inherit (self) outputs;

    inherit (nixpkgs) lib;

    allOverlays = import ./overlays {inherit inputs;};

    forEachSystem = f: lib.genAttrs (import systems) (system: f pkgsFor.${system});
    pkgsFor = lib.genAttrs (import systems) (system:
      import nixpkgs {
        inherit system;
        config.allowUnfree = true;
        overlays = lib.attrValues (removeAttrs allOverlays ["additions"]) ++ [allOverlays.additions];
      });
  in {
    inherit lib;

    nixosModules = import ./modules/host;
    homeModules = import ./modules/home;

    overlays = allOverlays;
    packages =
      forEachSystem (pkgs:
        removeAttrs (builtins.intersectAttrs (allOverlays.additions pkgs pkgs) pkgs) ["jail"]);

    nixosConfigurations = let
      mkHost = host: system:
        lib.nixosSystem {
          pkgs = pkgsFor.${system};
          specialArgs = {inherit inputs outputs;};
          modules = [./host/${host}];
        };
    in {
      yenn = mkHost "yenn" "x86_64-linux";
      geralt = mkHost "geralt" "x86_64-linux";
      roach = mkHost "roach" "x86_64-linux";
      regis = mkHost "regis" "x86_64-linux";
      triss = mkHost "triss" "aarch64-linux";
    };

    deploy.nodes = let
      mkNode = host: let
        cfg = self.nixosConfigurations.${host};
      in {
        hostname = host;
        profiles.system = {
          user = "root";
          sshUser = "maintenance";
          path = cfg.pkgs.deploy-rs.lib.activate.nixos cfg;
        };
      };
    in
      lib.genAttrs ["geralt" "regis" "roach" "triss"] mkNode;

    knownHosts = lib.concatStrings (lib.mapAttrsToList (name: node: "${node.hostname} ${builtins.readFile ./host/${name}/ssh_host_ed25519_key.pub}") self.deploy.nodes);
  };
}
