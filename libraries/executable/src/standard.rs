use file_system::{AccessFlags, Path};
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;
use virtual_file_system::{File, VirtualFileSystem};

use crate::ExecutableContext;
use crate::Result;

pub struct Standard<'a> {
    pub context: &'static ExecutableContext,
    pub standard_in: File<'a>,
    pub standard_out: File<'a>,
    pub standard_error: File<'a>,
}

impl<'a> Standard<'a> {
    pub async fn open(
        standard_in: &impl AsRef<Path>,
        standard_out: &impl AsRef<Path>,
        standard_error: &impl AsRef<Path>,
        task: TaskIdentifier,
        virtual_file_system: &'a VirtualFileSystem,
        context: &'static ExecutableContext,
    ) -> Result<Self> {
        Self::open_inner(
            standard_in.as_ref(),
            standard_out.as_ref(),
            standard_error.as_ref(),
            task,
            virtual_file_system,
            context,
        )
        .await
    }

    #[inline(never)]
    fn open_inner(
        standard_input: &Path,
        standard_output: &Path,
        standard_error: &Path,
        task: TaskIdentifier,
        virtual_file_system: &'a VirtualFileSystem,
        context: &'static ExecutableContext,
    ) -> SingleCopy<impl Future<Output = Result<Self>>> {
        single_copy(Self::open_inner_body(
            standard_input,
            standard_output,
            standard_error,
            task,
            virtual_file_system,
            context,
        ))
    }

    async fn open_inner_body(
        standard_input: &Path,
        standard_output: &Path,
        standard_error: &Path,
        task: TaskIdentifier,
        virtual_file_system: &'a VirtualFileSystem,
        context: &'static ExecutableContext,
    ) -> Result<Self> {
        let standard_input = virtual_file_system
            .open(&standard_input, AccessFlags::Read.into(), task)
            .await?;

        let standard_output = virtual_file_system
            .open(&standard_output, AccessFlags::Write.into(), task)
            .await?;

        let standard_error = virtual_file_system
            .open(&standard_error, AccessFlags::Write.into(), task)
            .await?;

        Ok(Self::new(
            context,
            standard_input,
            standard_output,
            standard_error,
        ))
    }

    pub fn new(
        context: &'static ExecutableContext,
        standard_in: File<'a>,
        standard_out: File<'a>,
        standard_error: File<'a>,
    ) -> Self {
        Self {
            context,
            standard_in,
            standard_out,
            standard_error,
        }
    }

    pub fn input<'s>(&'s mut self) -> &'s mut File<'a> {
        &mut self.standard_in
    }

    pub fn out<'s>(&'s mut self) -> &'s mut File<'a> {
        &mut self.standard_out
    }

    pub fn error<'s>(&'s mut self) -> &'s mut File<'a> {
        &mut self.standard_error
    }

    pub async fn duplicate(&self) -> io_error::Result<Self> {
        Ok(Self {
            context: self.context,
            standard_in: self.standard_in.duplicate().await?,
            standard_out: self.standard_out.duplicate().await?,
            standard_error: self.standard_error.duplicate().await?,
        })
    }

    pub fn split(self) -> (File<'a>, File<'a>, File<'a>) {
        (self.standard_in, self.standard_out, self.standard_error)
    }

    pub async fn close(self, virtual_file_system: &VirtualFileSystem) -> io_error::Result<()> {
        self.standard_in.close(virtual_file_system).await?;
        self.standard_out.close(virtual_file_system).await?;
        self.standard_error.close(virtual_file_system).await?;

        Ok(())
    }
}
