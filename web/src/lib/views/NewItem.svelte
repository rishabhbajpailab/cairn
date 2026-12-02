<script lang="ts">
  // Create an item of a chosen type from a full form (POST /api/v1/items). The capture box
  // stays the quick way in; this is for when you know what you're making (a bucket, say).
  import { api } from '../api';
  import { types } from '../plugins';
  import { openItem } from '../route.svelte';
  import { FieldError, compact, finish, form as loadForm, fromDraft, toDraft, type Draft, type Field } from '../schema';
  import type { FormHooks } from '../plugin-api';
  import type { TypeInfo } from '../types';
  import ItemForm from './ItemForm.svelte';

  let { onclose }: { onclose: () => void } = $props();

  let typeList = $state<TypeInfo[]>([]);
  let typeName = $state('todo');
  let fieldList = $state<Field[]>([]);
  let hooks: FormHooks = {};
  let draft = $state<Draft>({});
  let tags = $state('');
  let error = $state('');
  let errorField = $state('');
  let busy = $state(false);
  let dialog: HTMLDialogElement;

  $effect(() => {
    dialog.showModal();
    types().then((m) => {
      typeList = [...m.values()].filter((t) => t.creatable !== false).sort((a, b) => a.title.localeCompare(b.title));
      if (!typeList.some((t) => t.name === typeName) && typeList[0]) typeName = typeList[0].name;
    });
  });

  $effect(() => {
    const t = typeName;
    loadForm(t).then((f) => {
      if (t !== typeName) return;
      const fs = f.fields;
      fieldList = fs;
      hooks = f.hooks;
      // Start from schema defaults; keep anything already typed into a field of the same name.
      const fresh = toDraft(fs, Object.fromEntries(fs.filter((f) => f.default !== undefined).map((f) => [f.key, f.default])));
      for (const f of fs) if (f.kind === 'text' && draft[f.key]) fresh[f.key] = draft[f.key];
      draft = fresh;
      error = '';
      errorField = '';
    });
  });

  async function create(e: SubmitEvent) {
    e.preventDefault();
    error = '';
    errorField = '';
    let payload: Record<string, unknown>;
    try {
      // New items always use the base form (plus the plugin's `form` tweaks): an `editor`
      // renderer needs an existing item.
      payload = compact(finish(hooks, null, compact(fromDraft(fieldList, draft))));
    } catch (err) {
      if (err instanceof FieldError) {
        error = err.message;
        errorField = err.field;
        return;
      }
      throw err;
    }
    busy = true;
    try {
      const item = await api.create(typeName, payload, tags.split(/[,\s]+/).map((t) => t.replace(/^#/, '')).filter(Boolean));
      dialog.close(); // fires onclose
      openItem(item.id);
    } catch (err) {
      error = (err as Error).message;
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={dialog} class="new-item" onclose={onclose} aria-labelledby="new-h">
  <form onsubmit={create}>
    <header class="sheet-head">
      <h2 id="new-h">New item</h2>
      <button type="button" class="icon" onclick={() => dialog.close()} aria-label="Close">✕</button>
    </header>
    <div class="sheet-body">
      <div class="field">
        <label for="new-type">Type</label>
        <select id="new-type" bind:value={typeName}>
          {#each typeList as t (t.name)}<option value={t.name}>{t.title}</option>{/each}
        </select>
      </div>
      {#key typeName}
        <ItemForm fields={fieldList} bind:draft {errorField} idPrefix="new" />
      {/key}
      <div class="field">
        <label for="new-tags">Tags</label>
        <input id="new-tags" bind:value={tags} placeholder="Separated by spaces or commas" autocapitalize="none" autocomplete="off" />
      </div>
      {#if error}<p class="error" role="alert">{error}</p>{/if}
    </div>
    <footer class="sheet-foot">
      <button type="button" onclick={() => dialog.close()}>Cancel</button>
      <button type="submit" disabled={busy || !fieldList.length}>{busy ? 'Creating…' : 'Create'}</button>
    </footer>
  </form>
</dialog>
