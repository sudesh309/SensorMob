# 7. Original timestamps, separate clock relations

Status: accepted

**Context.** Several devices with independent clocks are compared later.

**Decision.** Never change a timestamp; store measured offsets with error bounds.

**Alternatives.** Rewriting to a common time hides errors and cannot be undone.

**Consequences.** Readers must apply the relation; CSV export does so in an extra column.
