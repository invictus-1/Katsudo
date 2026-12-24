// Setup itself, loaded by main.tsx once it knows the words.
import React from 'react';
import ReactDOM from 'react-dom/client';
import { Setup } from './Setup';

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <Setup />
  </React.StrictMode>,
);
