import React, { useState } from "react";
import { Button } from "./Button";
import * as Icons from "./icons";

type Props = { title: string; onClose?: () => void };

export const Dialog = ({ title, onClose }: Props) => {
  const [open, setOpen] = useState<boolean>(true);
  const close = () => {
    setOpen(false);
    onClose?.();
  };
  return (
    <div className="dialog">
      Some text
      <Button onClick={close}>{title}</Button>
      <Icons.Close size={16} />
      <Generic<string> value="x" />
      <Theme.Provider value={theme}>{items.map(renderItem)}</Theme.Provider>
      <Menu.Section.Row hidden {...rest}></Menu.Section.Row>
    </div>
  );
};

export default function App() {
  return <Dialog title="Hi" />;
}

export const Memo = React.memo(function Inner() {
  return <></>;
});
