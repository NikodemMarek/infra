{
  lib,
  config,
  ...
}: let
  cfg = config.services.flux;
  inherit (config.networking) hostName;
in {
  options.services.flux.enable = lib.mkEnableOption "installing Flux on the k3s cluster through the Flux Operator";

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = config.services.k3s.enable && config.services.k3s.role == "server";
        message = "services.flux deploys through the k3s server's manifests and charts, so it must be enabled on the k3s server only (services.k3s.enable = true, services.k3s.role = \"server\").";
      }
    ];

    services.k3s = {
      autoDeployCharts.flux-operator = {
        repo = "oci://ghcr.io/controlplaneio-fluxcd/charts/flux-operator";
        name = "flux-operator";
        version = "0.64.1";
        hash = "sha256-HARm8U7WMEG1UV0mOvhKMzIivfezR3VzSaEYxIVbsDQ=";
        targetNamespace = "flux-system";
        createNamespace = true;
        values.nodeSelector."kubernetes.io/hostname" = hostName;
      };

      manifests.flux-instance.content = {
        apiVersion = "fluxcd.controlplane.io/v1";
        kind = "FluxInstance";
        metadata = {
          name = "flux";
          namespace = "flux-system";
        };
        spec = {
          distribution = {
            version = "2.10.x";
            registry = "ghcr.io/fluxcd";
          };
          components = [
            "source-controller"
            "kustomize-controller"
            "helm-controller"
            "notification-controller"
          ];
          sync = {
            kind = "GitRepository";
            url = "https://github.com/NikodemMarek/infra";
            ref = "refs/heads/main";
            path = "clusters/dijkstra";
          };
          kustomize.patches = [
            {
              target.kind = "Deployment";
              patch = ''
                - op: add
                  path: /spec/template/spec/nodeSelector/kubernetes.io~1hostname
                  value: ${hostName}
              '';
            }
          ];
        };
      };
    };
  };
}
