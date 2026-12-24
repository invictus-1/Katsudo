// The app itself, loaded by main.tsx once it knows the words.
import React from 'react';
import ReactDOM from 'react-dom/client';
import { App } from './App';
import { speak } from './ds/katsudo';
import { duration, num, t, weekdays } from './words';

speak({ t, num, duration, weekdays });

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
