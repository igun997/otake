import './styles/theme.css';
import './styles/global.css';
import './styles/forms.css';
import './styles/markdown.css';
import './styles/drawer.css';
import './lib/stores/theme.svelte';
import { mount } from 'svelte';
import App from './App.svelte';

const target = document.getElementById('app');
if (!target) throw new Error('Missing #app element');

mount(App, { target });
