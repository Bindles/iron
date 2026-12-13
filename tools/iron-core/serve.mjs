// Explicit local opt-in. No compiler on Codefield's normal LAN deployment.
process.env.CODEFIELD_PORT='8789';
process.env.CODEFIELD_LAN='0';
process.env.IRON_GUEST=process.argv.includes('--guest')?'1':'0';
process.env.HOST='127.0.0.1';
process.env.IRON_CORE_URL=new URL('./api.mjs',import.meta.url).href;
await import('../../../Codefield-Current/server.js');
