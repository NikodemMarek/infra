# review-requests

Publishes `forge.review_requested` for merge/pull requests newly waiting for your review (`forge pr requested`).

```
review-requests [--exclude PROJECT]... HOST...
```

- `--exclude` skips projects (e.g. ones a bot approves).
- Runs on a timer wherever `services.agents.forgeHosts` is set (`yenn`, and the work laptop through `homeModules.agents`); extra args from `services.agents.reviewRequestsArgs`.
