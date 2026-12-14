import '@fontsource-variable/inter';
import '@fontsource-variable/jetbrains-mono';
import '@xyflow/react/dist/style.css';
import './styles.css';

import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { watchLinks } from './api';
import { watchDrops } from './images';
import { useStore } from './store';

// Once, outside React: strict mode would otherwise connect twice during development.
void useStore.getState().boot();
watchDrops();
watchLinks();

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
