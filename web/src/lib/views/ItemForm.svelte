<script lang="ts">
  // Generic payload editor, built from the type's JSON Schema (lib/schema.ts).
  import type { Draft, Field } from '../schema';

  let {
    fields,
    draft = $bindable(),
    readonly = false,
    errorField = '',
    idPrefix = 'f',
  }: { fields: Field[]; draft: Draft; readonly?: boolean; errorField?: string; idPrefix?: string } = $props();

  const id = (k: string) => `${idPrefix}-${k}`;
  /** Short inputs sit two to a row on wide screens. */
  const HALF = new Set(['bool', 'int', 'number', 'enum', 'datetime', 'color']);

  // A plugin-rendered field (`form.fields[key].render`). The draft holds its value as JSON
  // ('' when unset), so dirty-checking and saving work like any other field.
  const parse = (s: string | boolean) => (typeof s === 'string' && s !== '' ? JSON.parse(s) : undefined);
  function custom(el: HTMLElement, args: { f: Field; value: string | boolean; readonly: boolean }) {
    const { f } = args;
    const set = (v: unknown) => (draft[f.key] = v === undefined || v === null ? '' : JSON.stringify(v));
    const m = f.render!(el, { key: f.key, label: f.label, required: f.required, value: parse(args.value), readonly: args.readonly, set });
    return {
      update(next: typeof args) {
        if (next.value !== args.value) m.update(parse(next.value));
        args = next;
      },
      destroy: () => m.destroy(),
    };
  }

  function grow(el: HTMLTextAreaElement) {
    const fit = () => {
      el.style.height = 'auto';
      el.style.height = `${Math.min(el.scrollHeight + 2, 480)}px`;
    };
    fit();
    el.addEventListener('input', fit);
    return { destroy: () => el.removeEventListener('input', fit) };
  }
</script>

<div class="form-fields">
  {#each fields as f (f.key)}
    <div class="field" class:invalid={errorField === f.key} class:half={HALF.has(f.kind)}>
      {#if f.kind === 'bool'}
        <label class="check">
          <input type="checkbox" id={id(f.key)} bind:checked={draft[f.key] as boolean} disabled={readonly} />
          {f.label}
        </label>
      {:else}
        {#if f.kind === 'custom'}
          <span class="field-label">{f.label}{#if f.required}<span class="req" aria-hidden="true"> *</span>{/if}</span>
        {:else}
          <label for={id(f.key)}>
            {f.label}{#if f.required}<span class="req" aria-hidden="true"> *</span>{/if}
          </label>
        {/if}
        {#if f.kind === 'custom'}
          <div class="custom-field" id={id(f.key)} use:custom={{ f, value: draft[f.key], readonly }}></div>
        {:else if f.kind === 'enum'}
          <select id={id(f.key)} bind:value={draft[f.key]} disabled={readonly} required={f.required}>
            {#if !f.required}<option value="">—</option>{/if}
            {#each f.options ?? [] as o}<option value={o}>{o}</option>{/each}
          </select>
        {:else if f.kind === 'longtext'}
          <textarea id={id(f.key)} bind:value={draft[f.key]} rows="3" use:grow {readonly}></textarea>
        {:else if f.kind === 'json'}
          <textarea id={id(f.key)} class="mono" bind:value={draft[f.key]} rows="4" use:grow {readonly} spellcheck="false" placeholder={'{ }'}></textarea>
        {:else if f.kind === 'datetime'}
          <div class="row">
            <input id={id(f.key)} type="datetime-local" bind:value={draft[f.key]} {readonly} />
            {#if !readonly && !f.required && draft[f.key]}
              <button type="button" class="link" onclick={() => (draft[f.key] = '')}>Clear</button>
            {/if}
          </div>
        {:else if f.kind === 'int' || f.kind === 'number'}
          <input
            id={id(f.key)}
            type="number"
            inputmode={f.kind === 'int' ? 'numeric' : 'decimal'}
            step={f.kind === 'int' ? 1 : 'any'}
            min={f.min}
            max={f.max}
            value={draft[f.key]}
            oninput={(e) => (draft[f.key] = e.currentTarget.value)}
            {readonly}
          />
        {:else if f.kind === 'color'}
          <div class="row">
            <input
              type="color"
              aria-label={`${f.label} picker`}
              value={/^#[0-9a-f]{6}$/i.test(String(draft[f.key])) ? draft[f.key] : '#888888'}
              oninput={(e) => (draft[f.key] = e.currentTarget.value)}
              disabled={readonly}
            />
            <input id={id(f.key)} bind:value={draft[f.key]} {readonly} placeholder="#0d9488" />
          </div>
        {:else}
          <input id={id(f.key)} bind:value={draft[f.key]} {readonly} required={f.required} autocomplete="off" />
        {/if}
      {/if}
      {#if f.help && f.kind !== 'bool'}<small class="muted">{f.help}</small>{/if}
    </div>
  {/each}
</div>
