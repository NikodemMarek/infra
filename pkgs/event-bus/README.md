# event-bus

Publish and subscribe over NATS JetStream.

| Command | |
|---------|--|
| `event-pub TYPE` | publish an event; fails unless the stream stored it |
| `event-subscribe HANDLER SUBJECT...` | run `HANDLER` for each event, as a durable pull consumer named after the handler |
| `event-stream-ensure` | create the stream `EVENTS` |

- Stream `EVENTS`: subjects `events.>`, interest retention, 24 hours, 256 MB; created by `event-handlers` at start.
- Events published while a consumer is down are delivered on restart. A message is acked when it is pulled, before its handler runs.
- Subjects outside `events.` (`matrix-inbox`) stay core NATS.
