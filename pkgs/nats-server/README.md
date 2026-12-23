# nats-server

Local NATS with JetStream (`nats.conf`), run as a rootless podman container from `image.nix`.

- Leaf link to the hub on `triss` (`leafnodes.conf`, only with `services.agents.natsLeafnode`, on in `yenn`) denies `events.>`, `$SYS.>`, `$JS.>`, `$KV.>`, `$O.>`, `_INBOX.>`: events stay on the host.
