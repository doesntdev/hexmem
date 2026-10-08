// Exact-byte SHA256 values of the eleven released migrations at the audited
// f686faeddf135bdb07b2e1e3f53661b622ca98e6 baseline. Never regenerate from local files.
// Adoption is historical provenance, not proof of an old database's schema shape.
export const LEGACY_MIGRATION_HASHES: Readonly<Record<string, string>> = Object.freeze({
    '001_extensions.sql': '409e30ec02add4967884df8f1e9ffc92c2724f6f0be40cb775c57e5777746e58',
    '002_agents.sql': '34054d3960f0a9a8672c0c96d0592466857a03aeae13726d945d111f8f24d60f',
    '003_sessions.sql': 'e5ca34200f3053da669cac347a7b90bd86f583cb2a21acc3921e779e262da5d6',
    '004_structured_memory.sql': 'f3e10388831bd31f7bd343116093fcf8e222a4a5ee7f32e79afc5916c41244bb',
    '005_edges.sql': '591674dc5dab0253d9515c4355df510396976d3db19d519e7f4c7ba69f82f429',
    '006_indexes.sql': '38626c92d9b4d22121d77944637919f5dc0c8f405d39d1ae552abffd1b9e6560',
    '007_api_keys.sql': '2077d6d64ce231e078b1ca9709faac6d3a56e0766a60914638e72cc42e6a313a',
    '008_decay.sql': 'cd505186ed245cc90507c9e53b6369540c81bf4dfd2f5ce66c0a65d894e51555',
    '009_nullable_extraction_fields.sql': '4b2a8202cba3d1861135b87b6d5c7d4ca90c696b55e1e19091343056560fe9d6',
    '010_projects_columns.sql': '1bf7bf54504508328ce8bf6e22510f4a9cd61f723e7a8704f64ea74b06b426c4',
    '011_query_log.sql': '6d45b9e8725b7992e3686e7b3485d68afebe7125bdfec82822511c27c29bc0ae',
});
