/** Legacy messages must be owned by the session before they enter any read or
 * provider context. Keep this check in SQL so limits/counts never include them.
 */
export const OWNED_SESSION_MESSAGE_SQL = `EXISTS (
    SELECT 1 FROM sessions AS parent
    WHERE parent.id = session_messages.session_id
      AND parent.agent_id = session_messages.agent_id
)`;
