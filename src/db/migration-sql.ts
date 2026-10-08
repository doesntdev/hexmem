/** Reject transaction control in trusted migration scripts before execution.
 * This is a lexical boundary check, not a SQL validator: PostgreSQL validates the
 * statements. Quoted strings/identifiers, dollar bodies and nested comments are
 * skipped so PL/pgSQL BEGIN/END and comment text are not transaction commands.
 */
// PostgreSQL unquoted identifiers may continue with '$' and non-ASCII characters.
// Consume the complete token so a$tag$ never opens a dollar-quoted body.
const IDENTIFIER_START = /[A-Za-z_\u0080-\uffff]/;
const IDENTIFIER_PART = /[A-Za-z0-9_$\u0080-\uffff]/;
const IDENTIFIER = /^[A-Za-z_\u0080-\uffff][A-Za-z0-9_$\u0080-\uffff]*/;
const DOLLAR_QUOTE = /^\$(?:[A-Za-z_\u0080-\uffff][A-Za-z0-9_\u0080-\uffff]*)?\$/;

/** PostgreSQL quote continuation is whitespace with a CR/LF and optional line
 * comments, followed by another single quote. Block comments are not part of
 * scan.l's quotecontinue rule. Preserve the original in-string escape state.
 */
function continuedQuote(sql: string, start: number): number | null {
    let index = start;
    let newline = false;
    while (index < sql.length) {
        if (/[ \t\f\v]/.test(sql[index])) index++;
        else if (sql[index] === '\r' || sql[index] === '\n') { newline = true; index++; }
        else if (sql.startsWith('--', index)) {
            const end = sql.slice(index + 2).search(/[\r\n]/);
            if (end < 0) return null;
            index += end + 2;
        } else break;
    }
    return newline && sql[index] === "'" ? index + 1 : null;
}

export function hasTransactionControl(sql: string): boolean {
    let index = 0;
    let words: string[] = [];
    const forbidden = new Set(['BEGIN', 'COMMIT', 'END', 'ROLLBACK', 'ABORT', 'SAVEPOINT', 'RELEASE']);
    const prohibited = () => forbidden.has(words[0])
        || (words[0] === 'START' && words[1] === 'TRANSACTION')
        || (words[0] === 'PREPARE' && words[1] === 'TRANSACTION')
        || (words[0] === 'SET' && words[1] === 'TRANSACTION');
    while (index < sql.length) {
        if (sql.startsWith('--', index)) {
            const end = sql.slice(index + 2).search(/[\r\n]/);
            index = end < 0 ? sql.length : index + 2 + end + 1;
        } else if (sql.startsWith('/*', index)) {
            let depth = 1;
            index += 2;
            while (index < sql.length && depth) {
                if (sql.startsWith('/*', index)) { depth++; index += 2; }
                else if (sql.startsWith('*/', index)) { depth--; index += 2; }
                else index++;
            }
            if (depth) throw new Error('Unterminated SQL comment');
        } else if (sql[index] === "'" || sql[index] === '"') {
            const quote = sql[index++];
            const escape = quote === "'" && index > 1 && /[eE]/.test(sql[index - 2])
                && (index < 3 || !IDENTIFIER_PART.test(sql[index - 3]));
            let closed = false;
            while (index < sql.length) {
                if (escape && sql[index] === '\\') index += 2;
                else if (sql[index] === quote) {
                    if (sql[index + 1] === quote) index += 2;
                    else {
                        index++;
                        const continued = quote === "'" ? continuedQuote(sql, index) : null;
                        if (continued !== null) { index = continued; continue; }
                        closed = true;
                        break;
                    }
                } else index++;
            }
            if (!closed) throw new Error('Unterminated SQL quote');
        } else if (sql[index] === '$' && DOLLAR_QUOTE.test(sql.slice(index))) {
            const tag = DOLLAR_QUOTE.exec(sql.slice(index))![0];
            const end = sql.indexOf(tag, index + tag.length);
            if (end < 0) throw new Error('Unterminated SQL body');
            index = end + tag.length;
        } else if (sql[index] === ';') {
            if (prohibited()) return true;
            words = [];
            index++;
        } else if (IDENTIFIER_START.test(sql[index])) {
            const word = IDENTIFIER.exec(sql.slice(index))![0];
            if (words.length < 2) words.push(word.toUpperCase());
            index += word.length;
        } else index++;
    }
    return prohibited();
}
