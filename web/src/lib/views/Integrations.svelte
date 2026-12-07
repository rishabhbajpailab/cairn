<script lang="ts">
  import { ApiError, api } from '../api';
  import { toast, toastError } from '../toast.svelte';
  import type { ApiToken, Scope } from '../types';

  let { onlostaccess }: { onlostaccess: () => void } = $props();

  const KINDS: { scope: Scope; label: string; hint: string }[] = [
    { scope: 'capture', label: 'Capture only', hint: 'Phone shortcuts, scripts, cron jobs. Can only add captures, so it’s safe to keep on a device.' },
    { scope: 'read', label: 'Read only', hint: 'Look at items without changing them. Needs the GitHub sign-in too.' },
    { scope: 'write', label: 'Read and write', hint: 'Another browser or signed-in tool: everything except admin. Needs the GitHub sign-in too.' },
    { scope: 'admin', label: 'Admin', hint: 'Everything, including migrations and admin tokens. Rarely needed.' },
  ];

  let tokens = $state<ApiToken[] | null>(null);
  let canAdmin = $state(false);
  let loadError = $state('');
  let name = $state('');
  let scope = $state<Scope>('capture');
  let creating = $state(false);
  let created = $state<{ token: string; entry: ApiToken } | null>(null);
  let showRevoked = $state(false);

  const kinds = $derived(KINDS.filter((k) => k.scope !== 'admin' || canAdmin));
  const visible = $derived((tokens ?? []).filter((t) => showRevoked || !t.revoked));
  const revokedCount = $derived((tokens ?? []).filter((t) => t.revoked).length);
  const origin = location.origin;

  async function load() {
    try {
      const r = await api.tokens();
      tokens = r.tokens;
      canAdmin = r.can_admin;
      loadError = '';
    } catch (err) {
      loadError =
        err instanceof ApiError && err.status === 403
          ? 'This browser’s token can’t manage tokens. You need one with write scope.'
          : `Couldn’t load tokens: ${(err as Error).message}`;
    }
  }
  $effect(() => {
    load();
  });

  async function create(e: SubmitEvent) {
    e.preventDefault();
    if (!name.trim()) return;
    creating = true;
    try {
      created = await api.createToken(name.trim(), [scope]);
      name = '';
      await load();
    } catch (err) {
      toastError(err);
    } finally {
      creating = false;
    }
  }

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      toast('Copied');
    } catch {
      toast('Couldn’t copy: select the text and copy it yourself');
    }
  }

  async function revoke(t: ApiToken) {
    if (!t.id) return;
    const warning = t.current
      ? `Revoke “${t.name}”? This browser is using it, so you’ll be disconnected and need another token.`
      : `Revoke “${t.name}”? Anything using it stops working at once. This can’t be undone.`;
    if (!confirm(warning)) return;
    try {
      await api.revokeToken(t.id);
      if (created?.entry.id === t.id) created = null;
      if (t.current) return onlostaccess();
      toast(`Revoked “${t.name}”`);
      await load();
    } catch (err) {
      toastError(err);
    }
  }

  const when = (iso: string | null) => (iso ? new Date(iso).toLocaleDateString(undefined, { dateStyle: 'medium' }) : '');
  const curl = (token: string) =>
    `curl -X POST ${origin}/api/v1/capture \\\n  -H "Authorization: Bearer ${token}" \\\n  -H "Content-Type: text/plain" \\\n  --data "todo: try out my new token"`;
</script>

<section class="integrations">
  <h1>Integrations</h1>
  <p class="muted">
    Each phone, script or app that talks to Cairn gets its own token, so you can revoke one without touching the rest.
    Cairn stores only a hash: you see a token once, when you create it.
  </p>

  <form class="panel token-form" onsubmit={create}>
    <h2>New token</h2>
    <label class="field">
      Name
      <input bind:value={name} placeholder="e.g. iPhone shortcut" maxlength="48" autocomplete="off" required />
    </label>
    <fieldset>
      <legend>What it can do</legend>
      {#each kinds as k (k.scope)}
        <label class="kind" class:selected={scope === k.scope}>
          <input type="radio" name="scope" value={k.scope} bind:group={scope} />
          <span>
            <strong>{k.label}</strong>
            <small class="muted">{k.hint}</small>
          </span>
        </label>
      {/each}
    </fieldset>
    <div class="panel-foot">
      <button type="submit" disabled={creating || !name.trim()}>{creating ? 'Creating…' : 'Create token'}</button>
    </div>
  </form>

  {#if created}
    <div class="panel reveal" role="status">
      <div class="panel-head">
        <h2>“{created.entry.name}” is ready</h2>
        <button class="icon small push" onclick={() => (created = null)} aria-label="Hide token">✕</button>
      </div>
      <p class="notice">Copy it now. Cairn won’t show it again; if you lose it, revoke it and make a new one.</p>
      <div class="secret">
        <input readonly value={created.token} aria-label="New token" onfocus={(e) => e.currentTarget.select()} />
        <button type="button" onclick={() => copy(created!.token)}>Copy</button>
      </div>
      {#if created.entry.scopes.includes('capture')}
        <details open>
          <summary>Try it</summary>
          <pre>{curl(created.token)}</pre>
          <button type="button" class="link" onclick={() => copy(curl(created!.token))}>Copy command</button>
          <p class="muted small">
            On iPhone: a Shortcut with <em>Ask for Input</em>, then <em>Get Contents of URL</em> → POST
            <code>{origin}/api/v1/capture</code>, header <code>Authorization: Bearer &lt;token&gt;</code>, JSON body
            <code>text</code> = Shortcut Input. Step by step in docs/ingest.md § iOS Shortcut.
          </p>
        </details>
      {:else}
        <p class="muted small">
          Only <code>POST /api/v1/capture</code> is reachable without the GitHub sign-in, so use this token from a
          signed-in browser (paste it into Cairn there) or a tool that goes through the sign-in.
        </p>
      {/if}
    </div>
  {/if}

  <div class="panel">
    <div class="panel-head">
      <h2>Tokens</h2>
      {#if revokedCount}
        <label class="push small"><input type="checkbox" bind:checked={showRevoked} /> Show revoked ({revokedCount})</label>
      {/if}
    </div>
    {#if loadError}
      <p class="error" role="alert">{loadError}</p>
    {:else if !tokens}
      <p class="muted">Loading…</p>
    {:else if !visible.length}
      <p class="muted">No tokens yet.</p>
    {:else}
      <ul class="list">
        {#each visible as t (t.id ?? `config:${t.name}`)}
          <li class:revoked={t.revoked}>
            <span class="item">
              <span>
                <strong>{t.name}</strong>
                {#if t.current}<span class="chip current">this browser</span>{/if}
                {#if t.revoked}<span class="chip">revoked</span>{/if}
              </span>
              <small class="muted">
                {t.scopes.join(', ')} ·
                {t.source === 'config' ? 'from CAIRN_TOKENS in deploy/cairn.env' : `created ${when(t.created_at)}`}
              </small>
            </span>
            {#if t.source === 'stored' && !t.revoked}
              <button class="danger" onclick={() => revoke(t)}>Revoke</button>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</section>
