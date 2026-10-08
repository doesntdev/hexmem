import type { EmbeddingProvider } from '../../types/index.js';

// Provider state must not import the process entrypoint or start the server.
let provider: EmbeddingProvider | null = null;
export function getEmbeddingProvider(): EmbeddingProvider | null { return provider; }
export function setEmbeddingProvider(value: EmbeddingProvider | null): void { provider = value; }
