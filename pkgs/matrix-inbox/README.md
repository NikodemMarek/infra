# matrix-inbox

Runs signed `!host` commands from Matrix on `yenn`: a second `event-handlers` instance on `matrix.command.yenn` (core NATS) that verifies each command against `gateway.pub` (the `matrix-gateway` key) and replies with `matrix.send`.
