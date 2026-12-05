The `openai-chat` request writer copies each reasoning's stored block before it writes it into the body, which the `anthropic-messages` writer no longer does.

- Area: cineris-llm
- Owner: the maintainers

| Item | Who | When |
|---|---|---|
| **The difference.** Since the reasoning-once step ([steps/reasoning-once/answered.md](../steps/reasoning-once/answered.md)), a reasoning part holds its block as a frame without its text. The `anthropic-messages` writer borrows every stored block from the request and writes a reasoning's straight into the body from the frame and the text (`ReasoningPart::write_raw_object`), checked as one JSON object once, when the part was made. The `openai-chat` writer still rebuilds each reasoning's block as a string of its own (`ReasoningPart::raw`) and checks it at every request before laying its members into the message (`crates/cineris-llm/src/openai_chat/request.rs`): the same bytes, with one transient copy of each block a request. The maintainers left it, to keep the step to one writer. **Recommendation.** Give the `openai-chat` writer the same path when a provider that speaks it replays long reasoning, and measure its request's build time against the `anthropic-messages` one's (`perf_building_a_request_after_two_hundred_turns_of_reasoning`). | The maintainers | No date |
