<script lang="ts">
  import { EFFECTS } from '../backdrop/effects';
  import { CUSTOM_ID, THEMES, activeTheme, appearance, fromHex, toHex, type Mode } from '../theme.svelte';

  const swatch = (a: number[], b: number[]) => `linear-gradient(135deg, rgb(${a.join(' ')}), rgb(${b.join(' ')}))`;
</script>

<details class="appearance">
  <summary title="Theme and background">
    <span class="swatch" style:background={swatch(activeTheme().accent1, activeTheme().accent2)}></span>
    Theme
  </summary>
  <div class="appearance-menu">
    <fieldset>
      <legend>Colours</legend>
      <div class="themes">
        {#each THEMES as t (t.id)}
          <button
            type="button"
            class:selected={appearance.theme === t.id}
            onclick={() => (appearance.theme = t.id)}
            title={`${t.label} (${t.mode})`}
          >
            <span class="swatch" style:background={swatch(t.accent1, t.accent2)}></span>
            {t.label}
            <small>{t.mode}</small>
          </button>
        {/each}
        <button type="button" class:selected={appearance.theme === CUSTOM_ID} onclick={() => (appearance.theme = CUSTOM_ID)}>
          <span class="swatch" style:background={swatch(appearance.custom.accent1, appearance.custom.accent2)}></span>
          Custom
        </button>
      </div>
      {#if appearance.theme === CUSTOM_ID}
        <div class="custom">
          <label>
            Base
            <select bind:value={appearance.custom.mode}>
              {#each ['auto', 'light', 'dark'] as m}<option value={m as Mode}>{m}</option>{/each}
            </select>
          </label>
          <label>
            Accent 1
            <input type="color" value={toHex(appearance.custom.accent1)} oninput={(e) => (appearance.custom.accent1 = fromHex(e.currentTarget.value))} />
          </label>
          <label>
            Accent 2
            <input type="color" value={toHex(appearance.custom.accent2)} oninput={(e) => (appearance.custom.accent2 = fromHex(e.currentTarget.value))} />
          </label>
        </div>
      {/if}
    </fieldset>
    <fieldset>
      <legend>Background</legend>
      <div class="custom">
        <select bind:value={appearance.effect} aria-label="Background effect">
          <option value="random">Random each visit</option>
          {#each EFFECTS as e (e.id)}<option value={e.id}>{e.label}</option>{/each}
          <option value="off">Off (plain)</option>
        </select>
        <button type="button" onclick={() => (appearance.seed = Math.floor(Math.random() * 2 ** 31))} disabled={appearance.effect === 'off'} title="New random motion (and a new effect, if set to random)">
          Shuffle
        </button>
      </div>
      <p class="muted">Motion stops when your system asks for reduced motion.</p>
    </fieldset>
  </div>
</details>
