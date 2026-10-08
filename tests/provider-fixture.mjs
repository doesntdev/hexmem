// Explicit local transport fixture: echoes provider input into API-visible output.
// This proves ownership filtering, not real model quality or provider compatibility.
const allowedBase = 'https://generativelanguage.googleapis.com/';
globalThis.fetch = async (input, init) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    if (!url.startsWith(allowedBase)) throw new Error('Provider fixture refuses non-fixture network access');
    const body = JSON.parse(init?.body || '{}');
    if (url.includes(':embedContent')) {
        const values = Array(768).fill(0);
        values[0] = 1;
        return Response.json({ embedding: { values } });
    }
    if (!url.includes(':generateContent')) throw new Error('Unexpected fixture provider operation');
    const texts = body.contents.flatMap(content => content.parts.map(part => part.text || ''));
    const transcript = texts.find(text => text.includes('Conversation:')) || '';
    const extraction = texts.some(text => text.includes('knowledge extraction system'));
    const text = extraction ? JSON.stringify({
        facts: [{ content: `Transport fixture input ${transcript}`, confidence: 1, subject: 'fixture', tags: [] }],
        decisions: [], tasks: [], events: [],
    }) : `Transport fixture summary ${transcript}`;
    return Response.json({ candidates: [{ content: { role: 'model', parts: [{ text }] }, finishReason: 'STOP' }] });
};
