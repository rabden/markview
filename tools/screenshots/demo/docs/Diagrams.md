# Diagrams

Mermaid diagrams render in the page, in the theme's colors.

## Flowchart

```mermaid
flowchart LR
    A[Open file] --> B{Preview or edit?}
    B -->|Read| C[Preview]
    B -->|Write| D[Editor]
    D --> E[Save]
    C --> D
```

## Sequence

```mermaid
sequenceDiagram
    participant U as You
    participant V as markview
    participant F as File
    U->>V: Open notes.md
    V->>F: Read
    F-->>V: Markdown
    V-->>U: Rendered page
    U->>V: Ctrl+S
    V->>F: Write
```

## State

```mermaid
stateDiagram-v2
    [*] --> Preview
    Preview --> Edit: Ctrl+E
    Edit --> Preview: Ctrl+E
    Edit --> Saved: Ctrl+S
    Saved --> Preview
```

## Share of time

```mermaid
pie title Where the week goes
    "Writing" : 40
    "Reading" : 35
    "Planning" : 15
    "Review" : 10
```

## Plan

```mermaid
gantt
    title Beta schedule
    dateFormat YYYY-MM-DD
    section Build
    Editor polish :a1, 2026-03-01, 14d
    Library drafts :a2, after a1, 10d
    section Ship
    Public beta :a3, after a2, 7d
```
