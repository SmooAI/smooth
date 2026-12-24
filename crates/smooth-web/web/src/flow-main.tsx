// SmoothFlow in the browser: every repo's projects, the agents on them and their
// terminals (th-aa788a). A page of its own; `th` answers everything it asks.

import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import './globals.css';
import './flow.css';
import FlowPage from './FlowPage';

createRoot(document.getElementById('root')!).render(
    <StrictMode>
        <FlowPage />
    </StrictMode>,
);
