import { useEffect } from 'react';
import { Monitor, RefreshCw, Smartphone } from 'lucide-react';
import { useStore } from '../store';
import { Modal } from './Dialogs';
import { Button } from './ui';

/** Whether a phone is let in, and the way into switching that. Only in the app on the computer. */
export function PhoneRow() {
  const phone = useStore((s) => s.phone);
  const open = useStore((s) => s.setPhoneOpen);
  if (!phone) return null;
  const detail = phone.problem ? 'needs a look' : !phone.on ? 'off' : phone.connected > 0 ? `${phone.connected} connected` : 'on';
  return (
    <button type="button" className="provider" title="Use Arbor from your phone while it is on the same Wi-Fi as this computer" onClick={() => open(true)}>
      <Smartphone size={12} />
      <span>Phone</span>
      <span className={`provider-auth ${phone.problem ? 'tone-red' : ''}`}>{detail}</span>
    </button>
  );
}

export function PhoneDialog() {
  const open = useStore((s) => s.phoneOpen);
  const phone = useStore((s) => s.phone);
  const act = useStore((s) => s.phoneDo);
  const ask = useStore((s) => s.ask);
  const close = () => useStore.getState().setPhoneOpen(false);

  // Who is connected, and the computer's address, change without this window being told.
  useEffect(() => {
    if (!open) return;
    act('look');
    const again = setInterval(() => act('look'), 2000);
    return () => clearInterval(again);
  }, [open, act]);

  if (!open || !phone) return null;
  return (
    <Modal title="Phone" wide onClose={close} footer={<Button onClick={close}>Done</Button>}>
      <p className="modal-text">
        Use Arbor from your phone’s browser while the phone is on the same Wi-Fi as this computer. Nothing is installed on the phone, and nothing leaves your network. This computer has to stay on with Arbor open.
      </p>
      <label className="check">
        <input type="checkbox" checked={phone.on} onChange={(event) => act(event.target.checked ? 'on' : 'off')} />
        <span>Let my phone in</span>
      </label>
      {phone.problem && <p className="field-problem">{phone.problem}</p>}
      {phone.on && phone.link && (
        <div className="phone-link">
          {phone.code && <img className="phone-code" alt="A code to scan with your phone’s camera" src={`data:image/svg+xml;utf8,${encodeURIComponent(phone.code)}`} />}
          <div className="phone-how">
            <p>
              <strong>Point your phone’s camera at the code</strong> and open the link it finds. Add the page to your home screen to keep it like an app.
            </p>
            <p>
              On the phone this computer is called <strong>{phone.name}</strong>. With Arbor open to your phone on another computer too, the phone’s menu lists both: scan each one’s code once, then switch between them there.
            </p>
            <p className="phone-count">{phone.connected === 0 ? 'No phone is connected.' : phone.connected === 1 ? 'One phone is connected.' : `${phone.connected} are connected.`}</p>
            <p className="field-hint">
              Whoever has this code can run agents on this computer, so show it to nobody. On Wi-Fi you share with people you do not know, switch this off. If the phone stops finding Arbor, scan again: the computer’s address on the network can change.
            </p>
            <Button
              small
              icon={<RefreshCw size={13} />}
              onClick={() =>
                ask({
                  title: 'Make a new code?',
                  body: 'Every phone that scanned the old one is cut off until it scans the new one.',
                  action: 'Make a new code',
                  run: () => act('renew'),
                })
              }
            >
              Make a new code
            </Button>
          </div>
        </div>
      )}
    </Modal>
  );
}

/**
 * On a phone: the computer it is looking at, and the others on the network it can go to. Each
 * is its own page at its own address, which keeps the code that was scanned for it.
 */
export function Computers() {
  const computers = useStore((s) => s.computers);
  if (!computers) return null;
  return (
    <div className="computers">
      <div className="side-label">Computers</div>
      <div className="nav-item is-sub is-active" title="The computer you are looking at">
        <Monitor size={14} />
        <span className="nav-name">{computers.name}</span>
        <span className="nav-count">this one</span>
      </div>
      {computers.others.map((other) => (
        <button type="button" key={other.address} className="nav-item is-sub" title={`Switch to Arbor on ${other.name}`} onClick={() => location.assign(`${other.address}/`)}>
          <Monitor size={14} />
          <span className="nav-name">{other.name}</span>
        </button>
      ))}
      {computers.others.length === 0 && <p className="side-empty">Another computer shows here once Arbor on it is open to your phone.</p>}
    </div>
  );
}
