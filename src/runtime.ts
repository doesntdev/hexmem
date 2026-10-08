import { realpathSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/** Handles direct scripts and installed npm-bin symlinks without import side effects. */
export function isMainModule(url: string): boolean {
    if (!process.argv[1]) return false;
    try {
        return realpathSync(resolve(process.argv[1])) === realpathSync(fileURLToPath(url));
    } catch {
        return false;
    }
}
