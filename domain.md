# Adversary

Adversary explores sequences of operations on a real subsystem and records enough evidence to reproduce a failed check. This glossary covers the shipped Rust runner.

## Targets and checks

**Target**\
The subsystem under test, such as a replicated store that applies operations to several nodes.

**Adapter**\
The bridge between the **target** and the **engine**. It creates fresh state, exposes legal **actions**, applies them through the target’s APIs, and supplies **observations** and **checks**.

**Runner**\
A runnable pairing of an **adapter** with the **engine** and its configuration. One target repository can have a default runner and several named runners.

**Property**\
A claim about how the **target** should behave. For example, each node should apply a given operation at most once.

**Property catalog**\
A record of intended **properties**, their sources and their assumptions. A catalog entry alone says nothing about whether the **adapter** implements a corresponding **check**.

**Check**\
A read-only test of a **property** in the current state. For the at-most-once property, the check looks for a node whose application count for an operation exceeds one.

**Check scope**\
The set of **checks** active during a **run**. The shipped **runner** supports only “All” and cannot list or select individual checks, even when a **property catalog** exists.

## Exploration

**Engine**\
The part of Adversary that chooses among legal **actions** in a reproducible order and evaluates **checks** initially and after each completed **step**.

**Campaign**\
A bounded sequence of **runs** that stops at the first **violation** or execution error. Completing the budget cleanly means the checks passed in the states visited.

**Run**\
One exploration from fresh **target** state with a single **run seed**. A run can end with zero **steps** if an initial **check** fails or no **action** is legal.

**Master seed**\
The starting value shared by a **campaign**. Together with the **run** index, it determines each **run seed**.

**Run seed**\
The value that initializes the **adapter** and the **engine**’s action selection for one **run**.

**Action**\
A concrete operation with all its inputs, such as delivering a particular message to a particular node. An action is legal when the **adapter** offers it in the current state.

**Observation**\
A read-only description of **target** state at the start of a **run** or after a **step**.

**Step**\
One completed **action** paired with the resulting **observation**.

## Evidence and reproduction

**Violation**\
The first failed **check** in the adapter’s documented order at a given state. In the at-most-once example, the property ID is `at_most_once_apply`, the failure class is `duplicate_apply`, and the evidence identifies the node, operation and count.

**Trace**\
The initial **observation** followed by the ordered **steps** of a **run**. Its canonical hash identifies that sequence, so two runs can share a trace even if their checks disagree.

**Provenance**\
The recorded identity of the **target**, **runner** and build inputs used to produce a result.

**Failure bundle**\
The saved record of a **violation**, including its **trace**, **run seed**, configuration and **provenance**.

**Strict replay**\
A fresh execution of the recorded **actions** with matching **provenance** and configuration. Reproduction requires the same **trace** hash and the same **violation** ID, class and evidence at the same position.

**Invalid replay**\
A replay in which a recorded **action** cannot be decoded faithfully or is no longer legal in the state reached.

**Confirmed violation**\
A **violation** reproduced by two **strict replays** under stable **provenance**. Deciding whether the target is defective still requires reviewing the **property** and the **adapter**.

**Verification**\
A repeatability test comparing two explorations and an exact replay for each seed. Verification can succeed when all three executions report the same **violation**.

**Shrinking**\
A bounded search for a shorter legal sequence of **actions** that ends with the same **violation** ID and class. The resulting **failure bundle** retains its own evidence and **trace** hash.

**Infrastructure error**\
A problem preparing, executing or recording a **run**, such as a runner timeout. It leaves the affected **property** unresolved.
