<script lang="ts">
  import { ApiError, api, clearToken, getToken, setToken } from './lib/api';
  import Backdrop from './lib/backdrop/Backdrop.svelte';
  import { appearance, applyCss, palette, save } from './lib/theme.svelte';
  import { closeItem, closeTo, go, route, startRouting } from './lib/route.svelte';
  import { dismiss, toasts, type Toast } from './lib/toast.svelte';
  import { history, redo, startHistory, undo } from './lib/history.svelte';
  import Appearance from './lib/views/Appearance.svelte';
  import Board from './lib/views/Board.svelte';
  import Canvas from './lib/views/Canvas.svelte';
  import Inbox from './lib/views/Inbox.svelte';
  import Integrations from './lib/views/Integrations.svelte';
  import ItemDetail from './lib/views/ItemDetail.svelte';
  import Table from './lib/views/Table.svelte';

  $effect(() => startRouting());
  $effect(() => (hasToken ? startHistory() : undefined));
  let hasToken = $state(!!getToken());
  let tokenInput = $state('');
  let tokenError = $state('');
  let checking = $state(false);

  async function saveToken(e: SubmitEvent) {
    e.preventDefault();
    const t = tokenInput.trim();
    if (!t) return;
    checking = true;
    tokenError = '';
    setToken(t);
    try {
      await api.types(); // cheapest authenticated read: proves the token works
      hasToken = true;
      tokenInput = '';
    } catch (err) {
      clearToken();
      const status = err instanceof ApiError ? err.status : 0;
      tokenError =
        status === 401
          ? 'Cairn doesn’t recognise that token. It may have been revoked, or its sha256 isn’t in CAIRN_TOKENS yet (recreate the container after editing it).'
          : status === 403
            ? 'That token can’t read items (a capture-only token?). The web app needs a token with write scope.'
            : `Couldn’t reach Cairn: ${(err as Error).message}`;
    } finally {
      checking = false;
    }
  }

  const pal = $derived(palette());
  $effect(() => applyCss(pal));
  $effect(() => {
    // Track every saved field, then persist.
    JSON.stringify([appearance.theme, appearance.custom, appearance.effect]);
    save();
  });

  function signOut() {
    closeTo(-1);
    clearToken();
    hasToken = false;
  }

  function runToast(t: Toast) {
    const action = t.action; // read before dismissing: `t` is reactive and goes null
    dismiss(t.id);
    action?.run();
  }

  // No page scroll behind an open item (the sheet scrolls itself).
  $effect(() => {
    document.documentElement.classList.toggle('sheet-open', hasToken && route.stack.length > 0);
  });
</script>

<Backdrop choice={appearance.effect} seed={appearance.seed} palette={pal} />

<header>
  <strong>cairn</strong>
  {#if hasToken}
    <nav>
      <button class:active={route.view === 'inbox'} onclick={() => go('inbox')}>Inbox</button>
      <button class:active={route.view === 'table'} onclick={() => go('table')}>Table</button>
      <button class:active={route.view === 'canvas'} onclick={() => go('canvas')}>Canvas</button>
      <button class:active={route.view === 'board'} onclick={() => go('board')}>Board</button>
      <button class:active={route.view === 'integrations'} onclick={() => go('integrations')}>Integrations</button>
    </nav>
  {/if}
  <div class="push">
    {#if hasToken}
      <span class="history-buttons">
        <button
          class="icon"
          onclick={undo}
          disabled={!history.undo || history.busy}
          aria-label={history.undo ? `Undo: ${history.undo.summary}` : 'Nothing to undo'}
          title={history.undo ? `Undo: ${history.undo.summary} (Ctrl+Z)` : 'Nothing to undo'}>↶</button
        >
        <button
          class="icon"
          onclick={redo}
          disabled={!history.redo || history.busy}
          aria-label={history.redo ? `Redo: ${history.redo.summary}` : 'Nothing to redo'}
          title={history.redo ? `Redo: ${history.redo.summary} (Ctrl+Shift+Z)` : 'Nothing to redo'}>↷</button
        >
      </span>
    {/if}
    <Appearance />
    {#if hasToken}
      <button class="link" onclick={signOut} title="Forget the API token stored in this browser">Forget token</button>
    {/if}
  </div>
</header>

<main>
  {#if !hasToken}
    <section class="welcome">
      <h1>Welcome to Cairn</h1>
      <p>
        Cairn is your second brain: capture thoughts, to-dos and reminders from here, your phone, webhooks or Discord, then
        arrange them on a canvas. First, connect this browser with an API token.
      </p>
      <form class="capture" onsubmit={saveToken}>
        <input
          type="password"
          bind:value={tokenInput}
          placeholder="Paste your API token (write scope)"
          autocomplete="current-password"
          aria-label="API token"
        />
        <button type="submit" disabled={checking || !tokenInput.trim()}>{checking ? 'Checking…' : 'Connect'}</button>
      </form>
      {#if tokenError}<p class="error" role="alert">{tokenError}</p>{/if}
      <details>
        <summary>Don’t have a token yet?</summary>
        <ol>
          <li>Pick a long random string, for example <code>openssl rand -hex 32</code>. That’s your token; keep it secret.</li>
          <li>Run <code>make hash</code> in the Cairn checkout to get its sha256.</li>
          <li>
            Add <code>ui:write:&lt;sha256&gt;</code> to <code>CAIRN_TOKENS</code> in <code>deploy/cairn.env</code> (separate
            entries with <code>;</code>), then recreate the <code>cairn</code> container.
          </li>
          <li>Paste the token (not the hash) above. It’s kept in this browser only.</li>
        </ol>
        <p>
          Once one browser is connected, you can make tokens for other browsers, phones and scripts from
          <strong>Integrations</strong>, with no file editing or restart.
        </p>
        <p class="muted">More in <code>docs/ingest.md</code>.</p>
      </details>
    </section>
  {:else if route.view === 'inbox'}
    <Inbox ongotocanvas={() => go('canvas')} />
  {:else if route.view === 'table'}
    <Table />
  {:else if route.view === 'board'}
    <Board />
  {:else if route.view === 'integrations'}
    <Integrations onlostaccess={signOut} />
  {:else}
    <Canvas ongotoinbox={() => go('inbox')} />
  {/if}
</main>

{#if hasToken && route.stack.length}
  <!-- Light on purpose: the background effect should stay visible behind the glass. -->
  <div class="scrim" onclick={closeItem} aria-hidden="true"></div>
  {#each route.stack as id, i (id)}
    <ItemDetail {id} depth={i} count={route.stack.length} />
  {/each}
{/if}

{#if toasts.current}
  {@const t = toasts.current}
  <div class="toast" class:error-toast={t.error} role={t.error ? 'alert' : 'status'}>
    <span>{t.message}</span>
    {#if t.action}
      <button class="link" onclick={() => runToast(t)}>{t.action.label}</button>
    {/if}
    <button class="icon small" onclick={() => dismiss(t.id)} aria-label="Dismiss">✕</button>
  </div>
{/if}
