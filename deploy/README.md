# Deployment files

Templates bundled into each Linux release archive
(`lanius-cli-<version>-linux-<arch>.tar.gz`, built by
[`.github/workflows/linux-build.yml`](../.github/workflows/linux-build.yml)):

| File | Purpose |
|---|---|
| [`systemd/lanius.service`](systemd/lanius.service) | systemd user unit running `~/.local/bin/lanius` with `~/.config/lanius/config.json` |
| [`lanius.env.example`](lanius.env.example) | Template for the optional `~/.config/lanius/lanius.env` overrides |

[`kubernetes/lanius.yaml`](kubernetes/lanius.yaml) is an example Kubernetes
manifest for the container image built from the repo-root `Dockerfile` (not
part of the release archive); see [`docs/container.md`](../docs/container.md).

For the full install, configuration, upgrade, and troubleshooting guide, see
[`docs/deployment.md`](../docs/deployment.md)
([简体中文](../docs/zh-CN/deployment.md)).
