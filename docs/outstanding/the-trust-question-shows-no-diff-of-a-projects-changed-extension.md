The trust question shows a project's changed extension whole, with no diff against the version the person trusted.

- Area: cineris-core
- Owner: the maintainers

| Item | Who | When |
|---|---|---|
| **No diff for a project's extension.** Since step 29, a change of one of the user's own extensions is shown as a diff against its approved copy: in a proposal's review, in the review of a hand edit, and at `cineris ext add`. A change of a project's extension is asked about through the project's trust question, as in step 28. The question lists the extension in words from its manifest, its description, and the whole text it adds to the system prompt ([../security.md](../security.md), section 3). It shows no diff, because nothing of the trusted version is kept: `trust.toml` pins a project's extension by its hash alone. The design left this as an item ([../steps/29/answered.md](../steps/29/answered.md), section 5, "A project's extension"). **To do:** keep an approved copy of each project extension the person trusts, read back only when it hashes to the pin, as the user's are kept (`cineris_ext::approved`). Show each changed file's diff against it in the trust question. Where no copy is kept, say so and show the files whole, as `ext add` does. | The maintainers, with the step that next changes the trust question | Before the first release |
