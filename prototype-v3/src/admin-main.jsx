import './lib/setup.js';
import './lib/mu-icon.js';
import React from 'react';
import { createRoot } from 'react-dom/client';
import './admin/Admin.css';
import Admin from './admin/Admin.jsx';

createRoot(document.getElementById('root')).render(<Admin />);
