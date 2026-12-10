import './lib/setup.js';
import './lib/mu-icon.js';
import React from 'react';
import { createRoot } from 'react-dom/client';
import './muster/Muster.css';
import Muster from './muster/Muster.jsx';

createRoot(document.getElementById('root')).render(<Muster />);
