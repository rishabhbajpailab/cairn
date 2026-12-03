// Copy plugin renderers and payload schemas into public/ so they're served at
// /plugins/types/<name>/{views.js,schema.json} (the paths /api/v1/types advertises).
import { cp, mkdir, readdir, rm } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { join } from 'node:path';

const src = new URL('../../plugins/types/', import.meta.url).pathname;
const dst = new URL('../public/plugins/types/', import.meta.url).pathname;
await rm(dst, { recursive: true, force: true });
for (const name of await readdir(src)) {
  for (const f of ['views.js', 'schema.json']) {
    const file = join(src, name, f);
    if (!existsSync(file)) continue;
    await mkdir(join(dst, name), { recursive: true });
    await cp(file, join(dst, name, f));
    console.log(`plugins/types/${name}/${f}`);
  }
}
