import test from 'node:test'
import assert from 'node:assert/strict'
import {chargeSessions,estimate,filterPointsByDevice,observedDrop,pointTransport,status,isGap,runtimeTrend,sleepLabel,durationLabel,tone} from '../ui/model.mjs'
import {clock,stamp,ticks} from '../ui/chart.mjs'
import {dicts,getDict,liveTuningBadge,transportText} from '../ui/i18n.mjs'
const pt=(m,level,wireless=false,code=1)=>({t:m*60000,level,wireless,code,firmware:'1.10'})
test('wired 01 percent increase is labelled as inferred',()=>{
 const p=[pt(0,86),pt(4,87),pt(6,88)]
 const s=chargeSessions(p)
 assert.equal(s.length,1); assert.equal(s[0].reported,false)
 assert.equal(s[0].start.level,86);assert.equal(s[0].end.level,88)
 assert.match(status(p[2],p),/推测/);assert.equal(estimate(p),null)
})
test('firmware charge state, gap and unplug are distinct',()=>{
 const p=[pt(0,80),pt(2,81,false,2),pt(5,82),pt(9,82,true),pt(50,82),pt(55,83)]
 const s=chargeSessions(p)
 assert.equal(s.length,2)
 assert.equal(s[1].reported,true);assert.equal(s[1].end.t,5*60000)
 assert.equal(s[0].reported,false)
 assert.equal(chargeSessions([pt(0,40),pt(30,70)]).length,0)
 assert.ok(isGap(p[2],p[3]))
})
test('short or discontinuous discharge does not predict lifespan',()=>{
 const seq=Array.from({length:7},(_,i)=>pt(i*10,90-2*i,true))
 assert.equal(estimate(seq).remaining,6.5);assert.equal(observedDrop(seq),12)
 assert.equal(estimate(seq.slice(1)).remaining,null)
 for(const p of [pt(100,77,true),pt(70,81,true),pt(70,72,false),pt(70,72,true,2)])
   assert.equal(estimate([...seq,p])?.remaining??null,null)
 assert.equal(estimate([]),null)
})
test('stable, unreported wired power stays neutral',()=>{
 const seq=[pt(0,89),pt(3,89)]
 assert.equal(chargeSessions(seq).length,0)
 assert.equal(status(seq[1],seq),'USB 供电')
 assert.equal(status(null,[]),'未连接')
})

test('battery copy names the source of power and flags a low charge',()=>{
 const onBattery={code:0,wireless:true,level:73}
 assert.equal(status(onBattery,[]),'正在使用电池')
 assert.equal(status({...onBattery,level:14},[]),'电量偏低 · 正在使用电池')
 assert.equal(status({...onBattery,code:2},[]),'正在充电')
 assert.equal(status({code:1,wireless:false,level:100},[]),'电量已满')
 assert.equal(status({code:0,wireless:true,level:null},[]),'设备未上报电量')
 assert.deepEqual([[73,false,0],[14,false,0],[58,false,2],[null,true,0]].map(([level,wireless,code])=>tone({level,wireless,code})),['normal','low','charging','none'])
 assert.equal(tone(null),'normal')
})

test('device values are spelled out, not shown as raw numbers',()=>{
 assert.deepEqual([65535,180,600,45].map(sleepLabel),['从不','3 分钟','10 分钟','45 秒'])
 assert.equal(durationLabel(29),'29 分钟')
 assert.equal(durationLabel(0),'不足 1 分钟')
})

test('time labels stay short within a day and carry the date across days',()=>{
 const at=(d,h,m)=>new Date(2026,11,d,h,m).getTime()
 assert.equal(clock(at(22,9,5)),'09:05')
 assert.equal(stamp(at(22,14,2)),'12/22 14:02')
 assert.equal(stamp(at(22,14,31),at(22,14,2)),'14:31')
 assert.equal(stamp(at(23,0,20),at(22,23,50)),'12/23 00:20')
})

test('chart ticks land on round times and thin out on wider ranges',()=>{
 const at=(d,h,m)=>new Date(2026,11,d,h,m).getTime()
 const labels=(a,b,width)=>ticks(a,b,width).map(t=>t.date?new Date(t.t).getDate():clock(t.t))
 assert.deepEqual(labels(at(22,14,22),at(22,14,37),600),['14:25','14:30','14:35'])
 assert.deepEqual(labels(at(22,14,22),at(22,14,37),120),['14:30'])
 assert.deepEqual(labels(at(22,14,22),at(23,14,22),600),['18:00','00:00','06:00','12:00'])
 assert.deepEqual(labels(at(1,14,22),at(22,14,22),600),[8,15,22])
})

test('full-charge comparison requires six independent qualified periods',()=>{
 const one=(start,n)=>Array.from({length:7},(_,j)=>pt(start+10*j,96-j*n,true))
 const sessions=[...one(0,2),...one(90,2),...one(180,2),...one(270,4),...one(360,4),...one(450,4)]
 assert.equal(runtimeTrend(sessions.slice(0,35)).change,null)
 const trend=runtimeTrend(sessions)
 assert.equal(trend.segments,6);assert.equal(trend.change,-50)
 assert.equal(runtimeTrend([pt(0,70),pt(8,72)]).full,null)
})

test('multi-device battery points filter cleanly and distinguish 2.4G vs Bluetooth segments',()=>{
 const legacy=pt(0,80,true)
 const bt={...pt(10,78,true,0),device:'atk-v75x',transport:'蓝牙'}
 const filco={...pt(12,60,true,0),device:'filco-minila-r',transport:'蓝牙'}
 assert.equal(pointTransport(legacy),'2.4G')
 assert.equal(pointTransport(bt),'蓝牙')
 assert.equal(filterPointsByDevice([legacy,bt,filco],'atk-v75x').length,2)
 assert.equal(filterPointsByDevice([legacy,bt,filco],'filco-minila-r').length,1)
 assert.ok(isGap(legacy,bt))
})

test('zh and en i18n dictionaries stay key-synchronized',()=>{
 assert.deepEqual(Object.keys(dicts.zh).sort(),Object.keys(dicts.en).sort())
 assert.deepEqual(Object.keys(dicts.zh.tuningTitle).sort(),Object.keys(dicts.en.tuningTitle).sort())
 assert.deepEqual(Object.keys(dicts.zh.presets).sort(),Object.keys(dicts.en.presets).sort())
 assert.deepEqual(Object.keys(dicts.zh.tuningBadge).sort(),Object.keys(dicts.en.tuningBadge).sort())
 assert.deepEqual(Object.keys(dicts.zh.fnLockOptions).sort(),Object.keys(dicts.en.fnLockOptions).sort())
 assert.deepEqual(Object.keys(dicts.zh.popover).sort(),Object.keys(dicts.en.popover).sort())
 assert.deepEqual(Object.keys(dicts.zh.update).sort(),Object.keys(dicts.en.update).sort())
 assert.equal(dicts.zh.effects.length,dicts.en.effects.length)
 assert.equal(dicts.zh.swatchNames.length,dicts.en.swatchNames.length)
 assert.equal(transportText('en','蓝牙'),'Bluetooth')
 assert.equal(transportText('zh','蓝牙'),'蓝牙')
 assert.equal(liveTuningBadge('zh',true,false),'macOS 实时调节')
 assert.equal(liveTuningBadge('zh',false,true),'Windows 实时调节')
 assert.equal(liveTuningBadge('en',false,true),'Live Windows')
 assert.equal(liveTuningBadge('en',false,false),'Live Tuning')
 assert.match(dicts.zh.selectBtWriteTitle(false),/Windows/)
 assert.match(dicts.zh.selectBtWriteTitle(true),/macOS/)
 assert.equal(getDict('unknown'),dicts.zh)
})
