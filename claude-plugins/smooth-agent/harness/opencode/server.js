// OpenCode 2 loads a plugin's terminal part only when it has a server part too.
// There is nothing to do here: the server is one background process shared by
// every session, while a session's handle, SmoothFlow token and liveness belong
// to the terminal it is open in. See bus.js and tui.tsx.
export default { id: 'smooth-agent', setup() {} };
