# 14. Signing separate from building

Status: accepted

**Context.** Updates need the same signing key every time. A build runs many foreign programs: Gradle plugins, compilers, dependencies.

**Decision.** GitHub builds the APK unsigned. A second job on another machine signs and publishes it. Only that job gets the key and may write releases, and only for `main`. The key is a GitHub secret, never a file in the repository.

**Alternatives.** Signing within Gradle would show the key to every plugin. A key in the repository would be public. Signing by hand is safest, but then there are no automatic releases.

**Consequences.** Without the secrets a throwaway key is used, and such releases cannot be updated. Whoever may write to the repository can change the workflow and use the key.
