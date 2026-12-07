-- 1.1.0: undo/redo from the ops log (docs/data-model.md § Undo and redo).
-- Every op now logs `before` (the state it replaced). A batch that undoes or redoes another
-- says which in `reverts` ("undo:<batch>" | "redo:<batch>"); ordinary batches leave it out.
-- The append-only event in 0001 still holds: these rows are written once, never updated.
DEFINE FIELD reverts ON op TYPE option<string>;

-- Undo reads the newest rows written by the user.
DEFINE INDEX op_actor_at ON op FIELDS actor, at;
