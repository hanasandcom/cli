// Run only on the release host. No workspace access or local tool execution.
import { homedir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
const config = process.platform === 'darwin' ? join(homedir(),'Library/Application Support') :
    process.env.XDG_CONFIG_HOME || join(homedir(),'.config')
const {id,token} = await Bun.file(join(config,'hanasand/session.json')).json()
if (!id || !token) throw Error('Sign in with hanasand login')
const conversationId = crypto.randomUUID()
const socket = new WebSocket('wss://api.hanasand.com/api/client/ws/gpt')
function stop(reason) {
    console.error(reason)
    process.exit(1)
}
socket.onopen = () => socket.send(JSON.stringify({type:'auth',id,token}))
socket.onerror = () => stop('Inference socket error')
socket.onclose = () => stop('Inference socket closed')
let ready, pending
const authenticated = new Promise(resolve => { ready = resolve })
socket.onmessage = ({data}) => {
    const e = JSON.parse(data)
    if (e.type === 'auth_error') stop('Sign in again with hanasand login')
    if (e.type === 'auth_ok') ready()
    if (!pending || e.conversationId !== conversationId || e.assistantMessageId !== pending.turn) return
    if (e.type === 'prompt_error') stop('Authenticated inference error: ' + String(e.error || 'unknown').slice(0,150))
    if (e.type === 'prompt_delta') {
        if (e.delta && pending.first == null) {
            pending.first = Math.round(performance.now()-pending.start)
            console.error('FIRST_DELTA',pending.first)
        }
        pending.text += e.delta || ''
    }
    if (e.type === 'prompt_complete') {
        const content = e.content || pending.text
        if (!content) stop('Empty completion')
        console.log(JSON.stringify(process.argv.includes("--timed")
            ? {content, first_delta_ms:pending.first ?? null, completion_ms:Math.round(performance.now()-pending.start)}
            : content))
        console.error('AUTH_COMPLETE',e.generatedTokens ?? e.metrics?.generatedTokens ?? '-',Math.round(performance.now()-pending.start))
        pending.resolve()
        pending = null
    }
}
await authenticated
if (process.argv.includes("--check")) process.exit(0)
for await (const line of createInterface({input:process.stdin})) {
    const messages = JSON.parse(line)
    if (!Array.isArray(messages) || !messages.every(m => ['system','assistant','user'].includes(m.role) && (typeof m.content === 'string' || (m.role === 'user' && Array.isArray(m.content) && m.content.every(part => part.type === 'text' && typeof part.text === 'string'))))) stop('Invalid messages')
    const turn = crypto.randomUUID()
    await new Promise(resolve => {
        pending = {turn,resolve,text:'',start:performance.now()}
        socket.send(JSON.stringify({type:'prompt_request',conversationId,assistantMessageId:turn,
            clientName:'hanasand-inspur',scene3d:false,localActions:true,temperature:0.25,priority:'normal',
            messages:messages.map(({role,content})=>({role,content}))}))
    })
}
process.exit(0)
