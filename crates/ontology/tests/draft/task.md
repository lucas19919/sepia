# The drafting task

A firm has connected its ERP, whose schema is in `schema.sql`. Its goal is:

> Know early when late supplier deliveries threaten production, and let agents act on it.

Using only `SPEC.md`, write:

1. `ontology.yaml`: a small core for this goal, not the whole schema.
2. `bindings.yaml`: where each property comes from.
3. `connectors/<system>.yaml`: a profile for any external system an action calls. You don't know this
   firm's systems, so propose the smallest one you need and list its operations as business guesses.
4. `guesses.md`, with two lists:
   - **Language guesses:** every place where `SPEC.md` didn't tell you what to write, or was ambiguous or
     contradicted itself. Say what you did instead. This list matters most, so be honest and thorough.
   - **Business guesses:** what you assumed about this firm that the schema doesn't show.

Use whichever language features the goal needs, including actions that call an external system. Don't
look at any file other than `SPEC.md`, `schema.sql` and this one.

**The test passes when** the draft follows the spec, and **Language guesses** holds nothing that needs
fixing in the spec. Business guesses are expected, because people review them.
